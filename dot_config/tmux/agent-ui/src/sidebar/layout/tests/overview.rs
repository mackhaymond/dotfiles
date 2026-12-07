//! THE OVERVIEW (`crate::overview`, ⌥W ⇥): a BOARD of four columns (NEEDS
//! YOU, WORKING, DONE, IDLE) of two-row cards, the selected agent's live
//! pane under it, a one-row shelf; every agent and shell reachable exactly
//! once (a card, a kid chip, a `+N more`, a shelf chip, or counted); one
//! dim line per card, never wrapped; the band capped; the keys (a paste
//! swallowed); nothing panics.

use super::desk::{many, three};
use super::inbox::{ag, built_of, inbox_rows, report};
use super::*;
use crate::bands::BandOpts;
use crate::insight::AgentText;
use crate::menu::keys::{Key, Mouse};
use crate::menu::letters::Letter;
use crate::overview::feed::Content;
use crate::overview::model;
use crate::overview::nav::{self, Nav, Shown};
use crate::overview::render::{self as ov, Frame as OFrame, HitKind, Mode as OMode};
use crate::review::view::{LEFT, RIGHT};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The sizes the popup is opened at, and smaller ones.
const SIZES: [(u16, u16); 5] = [(197, 62), (222, 73), (140, 40), (120, 40), (100, 30)];

/// The inbox fixture plus a family in tmux (@16 and @17, kids of @12), a
/// second asking agent, a failed one and a done one in school.
fn families() -> Vec<String> {
    let tmux = [("space_index", "2"), ("space_color", "#94e2d5")];
    let school = [("space_index", "3"), ("space_color", "#f5c2e7")];
    let mut rows = inbox_rows();
    let r40 = report(40, 30);
    rows.push(ag("tmux", 6, "@16", "running", "kid one", 100, &[("child", "@12"), ("progress", &r40), tmux[0], tmux[1]]));
    rows.push(ag("tmux", 7, "@17", "idle", "kid two", 300, &[("child", "@12"), tmux[0], tmux[1]]));
    rows.push(ag("school", 3, "@23", "needs-input", "School asks", 30, &[("detail_kind", "ask"), ("detail", "Which class?"), school[0], school[1]]));
    rows.push(ag("school", 4, "@24", "failed", "Broken build", 50, &[("detail_kind", "fail"), ("detail", "3 tests failed in render.rs"), school[0], school[1]]));
    rows.push(ag("school", 5, "@25", "done", "Finished essay", 40, &[school[0], school[1]]));
    rows
}

/// `spaces` more spaces of `per` agents each (mixed states, a pin, a shell)
/// on top of [`many`]'s desk: more cards than any column holds.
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
            rows.push(ag(&sess, i as u32, &id, st, &title, 60 * (i + s) as i64, &more));
        }
        rows.push(row(&sess, per as u32 + 1, &format!("@{}", 1000 + s * 100 + 99), &[("path", "/x/sh"), sp[0], sp[1]]));
    }
    rows
}

/// One space of `n` idle agents (no needs, nothing working).
fn calm(n: usize) -> Vec<String> {
    let sp = [("space_index", "1"), ("space_color", "#b4befe")];
    let mut rows = vec![row("main", 0, "@1", &[("home", "1"), sp[0], sp[1]])];
    for i in 0..n {
        rows.push(ag("main", 1 + i as u32, &format!("@{}", 100 + i), "idle", &format!("idle {i}"), 600 * (i as i64 + 1), &[sp[0], sp[1]]));
    }
    rows
}

/// One space of `working` running agents (the first with a kid, never a
/// card) and `idle` idle ones: Mack's tabs are 1 and 8.
fn tabs(working: usize, idle: usize) -> Vec<String> {
    let sp = [("space_index", "1"), ("space_color", "#b4befe")];
    let mut rows = vec![row("main", 0, "@1", &[("home", "1"), sp[0], sp[1]])];
    let mut i = 1u32;
    for n in 0..working {
        rows.push(ag("main", i, &format!("@{}", 300 + n), "running", &format!("work {n}"), 60 * (n as i64 + 1), &[sp[0], sp[1]]));
        i += 1;
    }
    rows.push(ag("main", i, "@399", "idle", "the kid", 30, &[("child", "@300"), sp[0], sp[1]]));
    for n in 0..idle {
        rows.push(ag("main", i + 1 + n as u32, &format!("@{}", 400 + n), "idle", &format!("idle {n}"), 600 * (n as i64 + 1), &[sp[0], sp[1]]));
    }
    rows
}

fn v_of(rows: Vec<String>) -> ViewModel {
    built_of(rows, ("@2", "main"), "all", "spaces")
}

/// Every fixture: (name, view).
fn fixtures() -> Vec<(String, ViewModel)> {
    let sets: Vec<(&str, Vec<String>)> =
        vec![("inbox", inbox_rows()), ("three", three()), ("families", families()), ("many5", many(5)), ("many14", many(14)), ("crowd", crowd(8, 9)), ("calm", calm(4)), ("calm30", calm(30)), ("tabs", tabs(1, 8)), ("tabs6", tabs(6, 2))];
    let mut out: Vec<(String, ViewModel)> = sets.into_iter().map(|(n, r)| (n.to_string(), v_of(r))).collect();
    out.push(("families/inbox-view".into(), built_of(families(), ("@2", "main"), "all", "inbox")));
    out.push(("families/scoped".into(), built_of(families(), ("@2", "main"), "space", "spaces")));
    out
}

/// What the transcripts say: @14 a final message of two sentences, @11 a
/// last step and no label, @22 a final message that leads with a list.
fn texts() -> Content {
    let mut c = Content::default();
    let fin = |s: &str| AgentText { final_text: Some(s.into()), last_step: None };
    c.texts.insert("@14".into(), fin("The glow is gone now. The second sentence never shows."));
    c.texts.insert("@22".into(), fin("# Notes\n\n- a list item\n- another\n\nLecture 12 is written up. More after."));
    c.texts.insert("@11".into(), AgentText { final_text: None, last_step: Some("Running cargo test".into()) });
    c
}

fn opts(sel: Option<&str>) -> ov::Opts {
    ov::Opts { sel: sel.map(str::to_string), here: Some("@2".into()), ..ov::Opts::default() }
}

fn lay(v: &ViewModel, w: u16, h: u16) -> OFrame {
    ov::layout(v, &Content::default(), w, h, &opts(None))
}

fn lay_c(v: &ViewModel, c: &Content, w: u16, h: u16) -> OFrame {
    ov::layout(v, c, w, h, &opts(None))
}

fn paint(f: &OFrame) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, f.width, f.height));
    ov::paint(f, &mut buf);
    buf
}

fn text(f: &OFrame) -> String {
    ov::plain(&paint(f)).join("\n")
}

fn bo(v: &ViewModel) -> BandOpts {
    BandOpts { now: NOW as f64, fold_after: crate::view::FOLD_AFTER_DEFAULT, stale_after: crate::view::STALE_AFTER_DEFAULT, shells: v.shells }
}

/// A hit's rows on screen, as plain text, its width.
fn rows_of(f: &OFrame, key: &str) -> Vec<String> {
    let h = hit_of(f, key);
    let lines = ov::plain(&paint(f));
    (h.y..h.y + h.h).map(|y| lines[usize::from(y)].chars().skip(usize::from(h.x)).take(usize::from(h.w)).collect()).collect()
}

/// Every agent and shell exactly once (a card, a chip, `+N more`, or
/// counted), nobody else.
fn check_accounting(name: &str, v: &ViewModel, f: &OFrame) {
    let p = model::prepare(v);
    let want: BTreeMap<String, usize> = want(&p, bo(&p)).into_iter().map(|(_, w)| (w, 1)).collect();
    let mut got: BTreeMap<String, usize> = BTreeMap::new();
    for c in &f.covers {
        *got.entry(c.1.clone()).or_default() += 1;
    }
    assert_eq!(got, want, "{name} {}x{} ({:?}):\n{}", f.width, f.height, f.mode, text(f));
}

/// Every line and hit inside the screen.
fn check_bounds(name: &str, f: &OFrame) {
    for l in &f.lines {
        let w = crate::sidebar::layout::width(&l.segs);
        assert!(l.y < f.height && usize::from(l.x) + w <= usize::from(f.width), "{name}: line at ({}, {}) w {w} past {}x{}", l.x, l.y, f.width, f.height);
    }
    for h in &f.hits {
        assert!(h.x + h.w <= f.width && h.y + h.h <= f.height && h.w > 0 && h.h > 0, "{name}: hit {h:?} past {}x{}", f.width, f.height);
    }
}

/// Everything the overview must account for in a PREPARED view, keyed as
/// the frame's covers are ((session, window id)): every agent and shell of
/// every space, every pin, every desk tab, every parked row, and the kids
/// riding on any of them.
fn want(vm: &ViewModel, o: BandOpts) -> Vec<(String, String)> {
    let mut roots: Vec<&crate::view::Agent> = Vec::new();
    for sp in crate::bands::all_groups(vm) {
        roots.extend(sp.agents.iter().chain(crate::bands::shells_of(sp, o.shells)));
    }
    roots.extend(vm.pinned.iter().chain(&vm.desk).chain(vm.parked.iter().map(|p| &p.agent)));
    let mut v: Vec<(String, String)> =
        roots.iter().flat_map(|a| std::iter::once(*a).chain(&a.nested)).map(|a| (a.session.clone(), a.window_id.clone())).collect();
    v.sort();
    v.dedup();
    v
}

/// `win`'s letter in `v` (kids, pins and desk tabs too).
fn letter_of(v: &ViewModel, win: &str) -> Letter {
    let p = model::prepare(v);
    let found = p.agents().chain(&p.pinned).chain(&p.desk).flat_map(|a| std::iter::once(a).chain(&a.nested)).filter(|a| a.window_id == win).find_map(|a| a.letter);
    found.unwrap_or_else(|| panic!("{win} lettered"))
}

/// The hit of `key`: its card's when it has one.
fn hit<'f>(f: &'f OFrame, key: &str) -> Option<&'f ov::Hit> {
    f.hits.iter().find(|h| h.key == key && h.kind == HitKind::Card).or_else(|| f.hits.iter().find(|h| h.key == key))
}

fn hit_of<'f>(f: &'f OFrame, win: &str) -> &'f ov::Hit {
    hit(f, win).unwrap_or_else(|| panic!("{win} not a hit: {:?}", f.hits.iter().map(|h| &h.key).collect::<Vec<_>>()))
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

/// A nav on the frame `f` shows, settled.
fn nav_on(f: &OFrame) -> Nav {
    let mut n = Nav::default();
    n.settle(f);
    n
}

/// Each card in its state's column: NEEDS YOU (asking, failed) in
/// agent-jump's order, the others most recently active first; kids never a card.
#[test]
fn the_columns_and_their_order() {
    let f = lay(&v_of(families()), 197, 62);
    assert_eq!(f.mode, OMode::Board);
    let cols: Vec<Vec<&str>> = f.cols.iter().map(|c| c.iter().map(String::as_str).collect()).collect();
    // NEEDS YOU in agent-jump's order: failed first, then the oldest
    // question: @24 failed, @3 asks (2m), @23 asks (30s).
    assert_eq!(cols[0], ["@24", "@3", "@23"], "{}", text(&f));
    // WORKING by since, newest first: @12 (200s), @2 (300s), @11 (480s).
    assert_eq!(cols[1], ["@12", "@2", "@11"]);
    assert_eq!(cols[2], ["@25"]);
    assert_eq!(cols[3], ["@14", "@22", "@5", "@4", "@13", "@21"], "the pin @5 in its state's column");
    assert!(f.cols.iter().flatten().all(|k| k != "@16" && k != "@17"));
    let t = text(&f);
    for name in ["● NEEDS YOU  3", "● WORKING  3", "● DONE  1", "● IDLE  6"] {
        assert!(t.contains(name), "{name}: {t}");
    }
    // Every card drawn (the band holds six), each column at its own x.
    let xs: Vec<u16> = f.cols.iter().map(|c| hit_of(&f, &c[0]).x).collect();
    assert!(xs.windows(2).all(|p| p[0] < p[1]), "{xs:?}");
    for c in &f.cols {
        assert!(c.iter().all(|k| hit_of(&f, k).x == hit_of(&f, &c[0]).x));
    }
}

/// An empty column keeps its header (dim) and nothing else.
#[test]
fn an_empty_column_keeps_its_header() {
    let f = lay(&v_of(calm(3)), 140, 40);
    let t = text(&f);
    assert!(t.contains("● NEEDS YOU  0") && t.contains("● WORKING  0") && t.contains("● DONE  0") && t.contains("● IDLE  3"), "{t}");
    let buf = paint(&f);
    let lines = ov::plain(&buf);
    let x = crate::text::wez::dwidth(&lines[2][..lines[2].find("NEEDS").unwrap()]) as u16;
    assert_eq!(buf[(x, 2)].fg, Ink::Pal("overlay").color(), "dim");
    assert!(f.cols[0].is_empty() && f.cols[1].is_empty() && f.cols[2].is_empty());
}

/// Row 1: the logo, the letter, the title, the space; row 2 by state:
/// working `NN% label` (else the last step), asking the question, failed
/// the reason, done/idle the final message's opening sentence; the kids'
/// count and the age on the right. No reply body, no "You:" anywhere.
#[test]
fn a_cards_rows_per_state() {
    let v = v_of(families());
    let f = lay_c(&v, &texts(), 222, 73);
    let row2 = |k: &str| rows_of(&f, k)[1].clone();
    let r = rows_of(&f, "@2");
    let Letter::Single(c) = letter_of(&v, "@2") else { panic!("@2 a single letter") };
    assert!(r[0].contains(&format!(" {c} Agent collaboration")) && r[0].trim_end().ends_with("main"), "{r:?}");
    assert!(r[0].contains(crate::model::Harness::of("", "claude").glyph()), "the harness logo: {r:?}");
    assert!(row2("@2").trim_start().starts_with("80% running tests") && row2("@2").trim_end().ends_with("5m"), "{}", row2("@2"));
    assert!(row2("@11").contains("Running cargo test"), "no label: the last step: {}", row2("@11"));
    assert!(row2("@3").contains("Which deck?"), "{}", row2("@3"));
    assert!(row2("@24").contains("3 tests failed in render.rs"), "{}", row2("@24"));
    assert!(row2("@14").contains("The glow is gone now.") && !row2("@14").contains("second sentence"), "{}", row2("@14"));
    assert!(row2("@22").contains("Lecture 12 is written up.") && !row2("@22").contains("list item"), "the first PROSE paragraph: {}", row2("@22"));
    // A parent: its kids' count before the age.
    assert!(row2("@12").trim_end().ends_with("↳2 3m"), "{}", row2("@12"));
    // A pin: its letter like every card (what selects it), never the digit.
    let r5 = rows_of(&f, "@5");
    let l5 = crate::overview::card::letter_text(letter_of(&v, "@5"));
    assert!(r5[0].contains(&format!(" {l5} Class planning")) && !r5[0].contains(" 1 Class"), "{r5:?}");
    let t = text(&f);
    assert!(!t.contains("You:") && !t.contains("second sentence") && !t.contains("# Notes"), "{t}");
}

/// A working card's row 2 carries its ETR right before its number (`~12m
/// 80% running tests`), `+1m` peach once over; never on an asking card; a
/// narrow card drops it whole before its words get under 8 cells.
#[test]
fn a_working_cards_row_2_carries_its_etr() {
    let with = |rows: &mut Vec<String>, id: &str, at: i64| {
        let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some(id)).unwrap();
        let mut c: Vec<String> = rows[i].split('\x1f').map(String::from).collect();
        let k = crate::tmux::FIELDS.iter().position(|f| *f == "progress_eta").unwrap();
        c[k] = at.to_string();
        rows[i] = c.join("\x1f");
    };
    let mut rows = families();
    with(&mut rows, "@2", NOW + 720);
    with(&mut rows, "@3", NOW + 720);
    let v = v_of(rows.clone());
    let f = lay_c(&v, &texts(), 222, 73);
    let row2 = |f: &OFrame, k: &str| rows_of(f, k)[1].clone();
    assert!(row2(&f, "@2").trim_start().starts_with("~12m 80% running tests"), "{}", row2(&f, "@2"));
    println!("|{}|\n|{}|", rows_of(&f, "@2")[0], row2(&f, "@2"));
    assert!(!row2(&f, "@3").contains('~'), "{}", row2(&f, "@3"));
    for (w, h) in SIZES {
        let f = lay_c(&v, &texts(), w, h);
        if hit(&f, "@2").is_some() {
            let r = rows_of(&f, "@2");
            let t = r[1].trim_start();
            assert!(t.starts_with("~12m 80% ") || (t.starts_with("80% ") && !t.contains('~')), "{w}x{h}: {t}");
        }
    }
    // Over (its deadline 15 s past, its report 20 s old): `+1m`, in peach.
    with(&mut rows, "@2", NOW - 15);
    let a = v_of(rows).agents().find(|a| a.window_id == "@2").cloned().unwrap();
    assert_eq!(a.etr(NOW as f64).map(|e| (e.text(), e.over())), Some(("+1m".to_string(), true)));
    let x = crate::sidebar::layout::etr_seg(crate::progress::Cell::Fresh(80), a.etr(NOW as f64).unwrap(), "overlay2");
    assert_eq!(x, seg(" +1m", "peach"));
}

/// Row 2 is one line, cut with `…`, never wrapped: the row under a card is
/// its gap (blank), whatever the width.
#[test]
fn a_long_line_is_cut_never_wrapped() {
    let v = v_of(families());
    let mut c = texts();
    let long = "This opening sentence is far too long for any card on the board to show in full without wrapping onto another row of it.";
    c.texts.insert("@14".into(), AgentText { final_text: Some(long.into()), last_step: None });
    for (w, h) in SIZES {
        let f = lay_c(&v, &c, w, h);
        let r = rows_of(&f, "@14");
        assert!(r[1].contains('…') && !r[1].contains("another row"), "{w}x{h}: {r:?}");
        let lines = ov::plain(&paint(&f));
        let hh = hit_of(&f, "@14");
        let gap: String = lines[usize::from(hh.y + 2)].chars().skip(usize::from(hh.x)).take(usize::from(hh.w)).collect();
        assert!(gap.trim().is_empty(), "{w}x{h}: {gap:?}");
        assert_eq!(hh.h, 2);
    }
}

/// The selected card is lifted with an edge in its state's colour; the
/// others sit on the card ground.
#[test]
fn the_selection_shows() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    assert_eq!(f.sel.as_deref(), Some("@24"));
    let buf = paint(&f);
    let s = hit_of(&f, "@24");
    assert_eq!(buf[(s.x, s.y)].symbol(), "▎");
    assert_eq!(buf[(s.x, s.y)].fg, Ink::Pal("red").color());
    assert_eq!(buf[(s.x + 3, s.y + 1)].bg, Ink::Pal(crate::overview::card::LIFT_BG).color());
    let o = hit_of(&f, "@2");
    assert_eq!(buf[(o.x + 3, o.y + 1)].bg, Ink::Pal(crate::overview::card::CARD_BG).color());
    assert_ne!(buf[(o.x, o.y)].symbol(), "▎");
}

#[test]
fn every_agent_is_reachable_once_at_every_size() {
    for (name, v) in fixtures() {
        for (w, h) in SIZES.into_iter().chain([(101, 31), (250, 70), (300, 30), (99, 40), (120, 19), (60, 30), (40, 12)]) {
            let f = lay_c(&v, &texts(), w, h);
            check_bounds(&name, &f);
            check_accounting(&name, &v, &f);
        }
    }
}

/// More cards than a column holds: as many as fit, a dim `+N more` on the
/// column's last row; the selection scrolls into view.
#[test]
fn a_full_column_scrolls_and_says_more() {
    let v = v_of(calm(12));
    let f = lay(&v, 120, 40);
    let idle = &f.cols[3];
    assert_eq!(idle.len(), 12);
    let drawn: Vec<&String> = idle.iter().filter(|k| hit(&f, k).is_some()).collect();
    assert!(drawn.len() < 12 && !drawn.is_empty(), "{drawn:?}");
    let t = text(&f);
    let more = format!("+{} more", 12 - drawn.len());
    assert!(t.contains(&more), "{more}: {t}");
    let lines = ov::plain(&paint(&f));
    assert!(lines[usize::from(f.band.0 + f.band.1 - 1)].contains(&more), "on the band's last row");
    // Selecting the last one scrolls it in, the first ones out.
    let last = idle.last().unwrap().clone();
    let g = ov::layout(&v, &Content::default(), 120, 40, &opts(Some(&last)));
    assert_eq!(g.sel.as_deref(), Some(last.as_str()));
    assert!(hit(&g, &last).is_some() && hit(&g, &idle[0]).is_none() && g.offs[3] > 0, "{:?}", g.offs);
    check_accounting("scrolled", &v, &g);
    // ↓ from the last drawn card: the next one, scrolled in on the next frame.
    let (shown, now) = on_screen(&f);
    let mut nav = Nav::default();
    nav.sel = Some(drawn.last().unwrap().to_string());
    nav.act(Key::Down, &shown, now, &mut Fx::default());
    let next = idle[drawn.len()].clone();
    assert_eq!(nav.sel.as_deref(), Some(next.as_str()));
    let g = ov::layout(&v, &Content::default(), 120, 40, &opts(nav.sel.as_deref()));
    assert!(hit(&g, &next).is_some());
    // Sub-columns too: 30 idle at 222x40 is three sub-columns of five
    // drawn (the band capped at 16 rows), `+15 more`.
    let v = v_of(calm(30));
    let f = lay(&v, 222, 40);
    assert_eq!((f.subs[3], f.per[3]), (3, 5), "{}", text(&f));
    let drawn: Vec<&String> = f.cols[3].iter().filter(|k| hit(&f, k).is_some()).collect();
    assert_eq!(drawn.len(), 15);
    assert!(text(&f).contains("+15 more"), "{}", text(&f));
    let (shown, now) = on_screen(&f);
    let mut nav = Nav::default();
    nav.sel = Some(f.cols[3][14].clone());
    nav.act(Key::Down, &shown, now, &mut Fx::default());
    assert_eq!(nav.sel.as_deref(), Some(f.cols[3][15].as_str()), "↓ past the last drawn scrolls");
    let g = relay(&v, 222, 40, nav.sel.as_deref(), f.offs);
    assert!(hit(&g, &f.cols[3][15]).is_some() && g.offs[3] == 5, "a whole sub-column: {:?}", g.offs);
    check_accounting("scrolled subs", &v, &g);
    // Scrolled out above: `↑5` on IDLE's header line; `+N more` counts only
    // those below.
    let t = text(&g);
    let lines: Vec<&str> = t.lines().collect();
    assert!(lines[usize::from(g.band.0)].contains("● IDLE  30") && lines[usize::from(g.band.0)].trim_end().ends_with("↑5"), "{t}");
    assert!(lines[usize::from(g.band.0 + g.band.1 - 1)].contains("+10 more"), "{t}");
    assert!(!text(&f).lines().nth(usize::from(f.band.0)).unwrap().contains('↑'), "nothing above at first");
}

/// A frame laid out after `offs` (the last frame's scroll), `sel` selected.
fn relay(v: &ViewModel, w: u16, h: u16, sel: Option<&str>, offs: [usize; 4]) -> OFrame {
    ov::layout(v, &Content::default(), w, h, &ov::Opts { offs, ..opts(sel) })
}

/// The scroll sticks: it moves only as far as the selection needs (whole
/// sub-columns), so ← ↑ move the SELECTION on screen, not just the cards
/// under a selection pinned to the last slot.
#[test]
fn the_scroll_sticks_and_the_selection_moves() {
    let v = v_of(tabs(30, 0));
    let w = |f: &OFrame| f.cols[1].clone();
    let f = lay(&v, 200, 50);
    let cards = w(&f);
    assert_eq!((f.subs[1], f.per[1]), (3, 6), "{}", text(&f));
    // #25 selected: scrolled into view, in the last sub-column.
    let f = relay(&v, 200, 50, Some(&cards[24]), f.offs);
    let at = |f: &OFrame, k: &str| (hit_of(f, k).x, hit_of(f, k).y);
    let (x25, y25) = at(&f, &cards[24]);
    let off = f.offs[1];
    assert_eq!(off, 12);
    let step = |f: &OFrame, k: Key| {
        let (shown, now) = on_screen(f);
        let mut nav = nav_on(f);
        nav.act(k, &shown, now, &mut Fx::default());
        let sel = nav.sel.clone().unwrap();
        (relay(&v, 200, 50, Some(&sel), f.offs), sel)
    };
    // ←: one sub-column left, the cards where they were.
    let (g, sel) = step(&f, Key::Char(LEFT));
    assert_eq!(sel, cards[18]);
    assert_eq!(g.offs[1], off, "the cards stay put");
    let (x19, y19) = at(&g, &sel);
    assert!(x19 < x25 && y19 == y25, "visibly left: {x25} -> {x19}");
    assert_eq!(at(&g, &cards[24]), (x25, y25), "#25 still where it was");
    // ← again: the first sub-column drawn; again: the column scrolls one
    // sub-column, the selection stays in the first.
    let (g, sel) = step(&g, Key::Char(LEFT));
    assert_eq!((sel.as_str(), g.offs[1]), (cards[12].as_str(), off));
    let x13 = at(&g, &sel).0;
    let (g, sel) = step(&g, Key::Char(LEFT));
    assert_eq!((sel.as_str(), g.offs[1]), (cards[6].as_str(), off - 6));
    assert_eq!(at(&g, &sel).0, x13);
    // ↓ ↑: the selection moves down and back, nothing scrolls.
    let (g, sel) = step(&g, Key::Down);
    assert_eq!((sel.as_str(), g.offs[1]), (cards[7].as_str(), off - 6));
    let y8 = at(&g, &sel).1;
    let (g, sel) = step(&g, Key::Up);
    assert_eq!((sel.as_str(), g.offs[1]), (cards[6].as_str(), off - 6));
    assert!(at(&g, &sel).1 < y8);
    // → back across: no scroll until past the last sub-column drawn.
    let (g, sel) = step(&g, Key::Char(RIGHT));
    let (g, sel2) = step(&g, Key::Char(RIGHT));
    assert_eq!((sel.as_str(), sel2.as_str(), g.offs[1]), (cards[12].as_str(), cards[18].as_str(), off - 6));
    let (g, sel) = step(&g, Key::Char(RIGHT));
    assert_eq!((sel.as_str(), g.offs[1]), (cards[24].as_str(), off));
    check_accounting("sticky", &v, &g);
}

/// The list (a small window) shows a window of rows that holds the
/// selection: ↓ ⇥ and letters never leave it off screen, ⏎ always acts;
/// its header offers no ← →.
#[test]
fn the_list_follows_the_selection() {
    let v = v_of(calm(30));
    let f = lay(&v, 80, 20);
    assert_eq!(f.mode, OMode::List);
    let t = text(&f);
    assert!(t.lines().next().unwrap().contains("↑↓ move") && !t.contains("←→"), "{t}");
    let mut f = f;
    let mut fx = Fx::default();
    for i in 1..30 {
        let (shown, now) = on_screen(&f);
        let mut nav = nav_on(&f);
        let k = if i % 2 == 0 { Key::Down } else { Key::Tab };
        assert!(!nav.act(k, &shown, now, &mut fx));
        f = relay(&v, 80, 20, nav.sel.as_deref(), f.offs);
        let sel = f.sel.clone().unwrap();
        assert!(hit(&f, &sel).is_some(), "{i}: {sel} off screen:\n{}", text(&f));
        check_bounds("list", &f);
        check_accounting("list", &v, &f);
    }
    // At the bottom: the ones above counted, ⏎ goes to the selection.
    let sel = f.sel.clone().unwrap();
    assert_eq!(sel, f.cols[3][29]);
    assert!(text(&f).contains(&format!("↑{}", f.offs[0])) && f.offs[0] > 0, "{}", text(&f));
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    assert!(nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(fx.went.last(), Some(&Target::Go { win: sel.clone(), session: "main".into() }));
    // ↑ from there moves the selection up the window, not the window.
    let mut nav = nav_on(&f);
    nav.act(Key::Up, &shown, now, &mut Fx::default());
    let g = relay(&v, 80, 20, nav.sel.as_deref(), f.offs);
    assert_eq!(g.offs[0], f.offs[0]);
    assert!(hit_of(&g, nav.sel.as_deref().unwrap()).y < hit_of(&f, &sel).y);
}

/// The band's width goes where the cards are: an empty column is as wide
/// as its header (and a gutter); a column lays its cards out in as many
/// sub-columns (44 to 72 wide) as make the band the shortest. Mack's tabs
/// (1 working, 8 idle) at 222x73: WORKING one card wide, IDLE three
/// sub-columns of three, a 9-row band (25 with one card per column).
#[test]
fn the_width_goes_where_the_cards_are() {
    let f = lay(&v_of(tabs(1, 8)), 222, 73);
    let t = text(&f);
    assert_eq!(f.band.1, 1 + 3 * 3 - 1, "{t}");
    assert_eq!(f.subs, [0, 1, 0, 3], "{t}");
    assert_eq!(f.per[3], 3);
    let line = &ov::plain(&paint(&f))[2];
    // NEEDS YOU and DONE: their headers' width.
    let col_x = |name: &str| crate::text::wez::dwidth(&line[..line.find(name).unwrap()]) - 3;
    assert_eq!(col_x("WORKING"), 15 + 2 + 1, "NEEDS YOU is its header and a gutter: {line}");
    assert_eq!(col_x("IDLE") - col_x("DONE"), 10 + 2 + 1, "DONE too: {line}");
    let buf = paint(&f);
    assert_eq!(buf[(col_x("DONE") as u16 + 1, 2)].fg, Ink::Pal("overlay").color(), "dim");
    // WORKING one card, IDLE's three sub-columns, each 44..72 wide.
    let w = hit_of(&f, "@300");
    assert!((44..=72).contains(&w.w), "{w:?}");
    let idle = &f.cols[3];
    let xs: Vec<u16> = idle.iter().map(|k| hit_of(&f, k).x).collect();
    let ys: Vec<u16> = idle.iter().map(|k| hit_of(&f, k).y).collect();
    assert!(idle.iter().all(|k| (44..=72).contains(&hit_of(&f, k).w)));
    // Filled top to bottom, then the next sub-column.
    assert_eq!(&xs[..3], [xs[0]; 3]);
    assert_eq!(&xs[3..6], [xs[3]; 3]);
    assert_eq!(&xs[6..], [xs[6]; 2]);
    assert!(xs[0] > w.x && xs[0] < xs[3] && xs[3] < xs[6], "{xs:?}");
    assert_eq!(ys, [3, 6, 9, 3, 6, 9, 3, 6], "{t}");
    // The width is used: the last sub-column ends at the screen's edge.
    let last = hit_of(&f, &idle[7]);
    assert_eq!(last.x + last.w, 222);
    // The pane gets the rest.
    assert_eq!(f.pane.3, 73 - ov::TOP - 1 - 9 - 1);
    // One card alone is at most 72 wide, the rest left blank.
    let f = lay(&v_of(calm(1)), 222, 73);
    assert_eq!(hit_of(&f, "@100").w, 72);
}

/// ← → step to the neighbouring sub-column at the same row (its last card
/// when shorter), then on to the next non-empty column; ↑ ↓ stay in the
/// sub-column.
#[test]
fn arrows_cross_sub_columns_and_columns() {
    let f = lay(&v_of(tabs(1, 8)), 222, 73);
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    assert_eq!(nav.sel.as_deref(), Some("@300"));
    let mut go = |k: Key, want: &str| {
        assert!(!nav.act(k, &shown, now, &mut Fx::default()));
        assert_eq!(nav.sel.as_deref(), Some(want), "{k:?}");
    };
    // IDLE: @400 @403 @406 / @401 @404 @407 / @402 @405 (rows).
    go(Key::Char(LEFT), "@300");
    go(Key::Char(RIGHT), "@400");
    go(Key::Down, "@401");
    go(Key::Char(RIGHT), "@404");
    go(Key::Char(RIGHT), "@407");
    go(Key::Char(RIGHT), "@407");
    go(Key::Down, "@407");
    go(Key::Up, "@406");
    go(Key::Up, "@406");
    go(Key::Char(LEFT), "@403");
    go(Key::Down, "@404");
    go(Key::Down, "@405");
    go(Key::Down, "@405");
    go(Key::Char(RIGHT), "@407");
    go(Key::Char(LEFT), "@404");
    go(Key::Char(LEFT), "@401");
    go(Key::Down, "@402");
    go(Key::Char(LEFT), "@300");
    // Into a column of sub-columns from the right: its last sub-column.
    let f = lay(&v_of(tabs(6, 2)), 222, 73);
    assert_eq!((f.subs, f.per), ([0, 3, 0, 1], [0, 2, 0, 2]), "{}", text(&f));
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    let mut go = |k: Key, want: &str| {
        assert!(!nav.act(k, &shown, now, &mut Fx::default()));
        assert_eq!(nav.sel.as_deref(), Some(want), "{k:?}");
    };
    let w = f.cols[1].clone();
    go(Key::Char(RIGHT), &w[2]);
    go(Key::Char(RIGHT), &w[4]);
    go(Key::Char(RIGHT), "@400");
    go(Key::Down, "@401");
    go(Key::Char(LEFT), &w[5]);
    go(Key::Char(LEFT), &w[3]);
    go(Key::Up, &w[2]);
}

/// The band: as tall as its tallest column wants, at most 2/5 of the
/// screen, never leaving the pane under PANE_MIN rows; the pane and the
/// shelf take the rest exactly.
#[test]
fn the_band_is_capped() {
    for (name, v) in fixtures() {
        for (w, h) in SIZES.into_iter().chain([(120, 20), (140, 24), (200, 100)]) {
            let f = lay(&v, w, h);
            if f.mode != OMode::Board {
                continue;
            }
            let most = f.cols.iter().map(Vec::len).max().unwrap().max(1) as u16;
            let (by, bh) = f.band;
            assert_eq!(by, ov::TOP);
            assert!(bh <= (1 + 3 * most - 1).max(3), "{name} {w}x{h}: band {bh} for {most}");
            assert!(bh <= (h * 2 / 5).max(3) && bh >= 3, "{name} {w}x{h}: band {bh}");
            let (_, py, pw, ph) = f.pane;
            assert!(ph >= ov::PANE_MIN, "{name} {w}x{h}: pane {ph}");
            assert_eq!((py, pw), (by + bh + 1, w), "{name}: the rail between");
            assert_eq!(py + ph, f.shelf, "{name}");
            assert_eq!(f.shelf, h - 1, "{name}");
        }
    }
    // A short board: exactly what its tallest sub-column needs (3 cards in
    // two sub-columns at 140: 2 rows of cards).
    let f = lay(&v_of(calm(3)), 140, 60);
    assert_eq!((f.subs[3], f.band.1), (2, 1 + 3 * 2 - 1));
    // One sub-column each when there's no room for more (3 cards: 9 rows).
    let f = lay(&v_of(calm(3)), 100, 60);
    assert_eq!((f.subs[3], f.band.1), (1, 1 + 3 * 3 - 1));
}

/// ← → go to the next non-empty column at the same row (else its last
/// card); ↑ ↓ stay in the column, never wrapping.
#[test]
fn arrows_move_across_and_down_the_columns() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let mut nav = nav_on(&f);
    let mut go = |k: Key, want: &str| {
        assert!(!nav.act(k, &shown, now, &mut fx));
        assert_eq!(nav.sel.as_deref(), Some(want), "{k:?}");
    };
    go(Key::Char(RIGHT), "@12");
    go(Key::Down, "@2");
    // DONE has one card: its last.
    go(Key::Char(RIGHT), "@25");
    go(Key::Char(RIGHT), "@14");
    go(Key::Char(RIGHT), "@14");
    go(Key::Down, "@22");
    go(Key::Down, "@5");
    go(Key::Char(LEFT), "@25");
    go(Key::Char(LEFT), "@12");
    go(Key::Down, "@2");
    go(Key::Down, "@11");
    go(Key::Down, "@11");
    go(Key::Char(LEFT), "@23");
    go(Key::Up, "@3");
    go(Key::Up, "@24");
    go(Key::Up, "@24");
    go(Key::Char(LEFT), "@24");
    assert!(fx.went.is_empty(), "moving goes nowhere");
    // Empty columns are skipped: calm has only IDLE.
    let f = lay(&v_of(calm(3)), 140, 40);
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    let first = nav.sel.clone();
    assert!(!nav.act(Key::Char(LEFT), &shown, now, &mut Fx::default()));
    assert_eq!(nav.sel, first);
}

/// ⇥ walks every card in column order (NEEDS YOU first), wrapping.
#[test]
fn tab_cycles_needs_you_first() {
    let f = lay(&v_of(families()), 197, 62);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let mut nav = nav_on(&f);
    let ring: Vec<String> = f.cols.iter().flatten().cloned().collect();
    let mut seen = vec![nav.sel.clone().unwrap()];
    for _ in 0..ring.len() {
        nav.act(Key::Tab, &shown, now, &mut fx);
        seen.push(nav.sel.clone().unwrap());
    }
    assert_eq!(&seen[..4], ["@24", "@3", "@23", "@12"], "{seen:?}");
    assert_eq!(seen.last(), seen.first(), "it wraps");
    nav.act(Key::BackTab, &shown, now, &mut fx);
    assert_eq!(nav.sel.as_deref(), Some("@21"), "⇧⇥ from the first: the last");
}

/// The default: the first needs-you card, else his own tab's, else the
/// first working card, else the first card; a selection holds while its
/// card is on the board.
#[test]
fn the_default_selection() {
    let pick = |rows: Vec<String>, here: Option<&str>| {
        let f = ov::layout(&v_of(rows), &Content::default(), 197, 62, &ov::Opts { here: here.map(str::to_string), ..ov::Opts::default() });
        nav_on(&f).sel
    };
    assert_eq!(pick(families(), Some("@2")).as_deref(), Some("@24"));
    let calm_fam: Vec<String> = families().into_iter().map(|r| r.replace("needs-input", "idle").replace("failed", "idle")).collect();
    assert_eq!(pick(calm_fam.clone(), Some("@14")).as_deref(), Some("@14"), "his own tab, even idle");
    assert_eq!(pick(calm_fam, Some("@nowhere")).as_deref(), Some("@12"), "the first working");
    assert_eq!(pick(calm(3), None).as_deref(), Some("@100"), "the first card");
    let v = v_of(families());
    let f = ov::layout(&v, &Content::default(), 140, 40, &opts(Some("@14")));
    assert_eq!(f.sel.as_deref(), Some("@14"));
    let gone: Vec<String> = families().into_iter().filter(|r| !r.split('\x1f').any(|x| x == "@14")).collect();
    let f = ov::layout(&v_of(gone), &Content::default(), 140, 40, &opts(Some("@14")));
    assert_eq!(f.sel.as_deref(), Some("@24"), "gone: the default");
}

#[test]
fn letters_select_and_go() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    // @12's letter, typed: its card selected; ⏎: go there and close.
    let Letter::Single(c) = letter_of(&v, "@12") else { panic!("@12 has a single letter") };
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
    // A shell's letter: not on the board, straight there.
    for k in ["@15"] {
        let (l, t) = f.letters.iter().find(|(_, t)| matches!(t, Target::Go { win, .. } | Target::Shell { win, .. } if win == k)).cloned().unwrap_or_else(|| panic!("{k} lettered"));
        let Letter::Single(c) = l else { continue };
        let mut fx = Fx::default();
        assert!(Nav::default().act(Key::Char(c), &shown, now, &mut fx), "{k}");
        assert_eq!(fx.went, [t]);
    }
    // A letter on nobody says so.
    if let Some(c) = ('a'..='z').find(|c| !f.letters.iter().any(|(l, _)| *l == Letter::Single(*c))) {
        let mut fx = Fx::default();
        let mut nav = Nav::default();
        assert!(!nav.act(Key::Char(c), &shown, now, &mut fx));
        assert!(nav.msg.is_some() && fx.went.is_empty());
    }
}

/// A click on a card goes there; on the live pane (or its rail), to the
/// selected agent; on a kid's chip, to the kid; on a shelf chip, there.
#[test]
fn clicks_on_cards_the_pane_and_chips() {
    let v = v_of(families());
    let f = ov::layout(&v, &Content::default(), 197, 62, &opts(Some("@12")));
    let (shown, now) = on_screen(&f);
    let h = hit_of(&f, "@2").clone();
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(h.x + h.w - 1, h.y + h.h - 1), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@2".into(), session: "main".into() }]);
    // The pane: the selected agent, @12.
    let (_, py, pw, ph) = f.pane;
    for (x, y) in [(pw / 2, py + ph / 2), (0, py - 1), (pw - 1, py + ph - 1)] {
        let mut fx = Fx::default();
        assert!(Nav::default().act(click(x, y), &shown, now, &mut fx), "({x}, {y})");
        assert_eq!(fx.went, [Target::Go { win: "@12".into(), session: "tmux".into() }], "({x}, {y})");
    }
    // Its kids are chips on the rail.
    let k = f.hits.iter().find(|h| h.key == "@16" && h.kind == HitKind::Kid).expect("@16's chip").clone();
    assert_eq!(k.y, py - 1);
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(k.x + 1, k.y), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@16".into(), session: "tmux".into() }]);
    let rail = &ov::plain(&paint(&f))[usize::from(py - 1)];
    assert!(rail.contains("Sidebar inbox view") && rail.contains("live") && rail.contains("● kid one") && rail.contains("● kid two"), "{rail}");
    // A space on the shelf.
    let home = hit_of(&f, "home:main").clone();
    assert_eq!((home.kind, home.y), (HitKind::Chip, f.shelf));
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(home.x, home.y), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Session("main".into())]);
    // A release, the wheel, the header rule do nothing.
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(Key::Mouse(Mouse { button: 0, col: h.x, row: h.y, press: false }), &shown, now, &mut fx));
    assert!(!nav.act(Key::Mouse(Mouse { button: 64, col: h.x, row: h.y, press: true }), &shown, now, &mut fx));
    assert!(!nav.act(click(f.width - 1, 1), &shown, now, &mut fx));
    assert!(fx.went.is_empty());
}

/// The rail takes the state's colour only when the agent needs him.
#[test]
fn the_rail_is_loud_only_for_needs_you() {
    let v = v_of(families());
    for (sel, hue) in [("@3", "yellow"), ("@24", "red"), ("@12", "surface2"), ("@14", "surface2")] {
        let f = ov::layout(&v, &Content::default(), 197, 62, &opts(Some(sel)));
        let buf = paint(&f);
        assert_eq!(buf[(0, f.pane.1 - 1)].fg, Ink::Pal(hue).color(), "{sel}");
    }
}

/// The live pane: the selected agent's capture, its newest rows,
/// left-aligned; another agent's last capture dimmed until this one's
/// lands; nothing at all with no agents.
#[test]
fn the_live_pane_shows_the_newest_rows() {
    let v = v_of(families());
    let cap: String = (1..=80).map(|i| format!("\x1b[32mline {i}\x1b[0m\n")).collect();
    let mut c = Content { peek: Some(("@24".into(), crate::actions::peek_from_capture(&cap, 80))), ..Content::default() };
    let f = lay_c(&v, &c, 197, 62);
    assert_eq!(f.sel.as_deref(), Some("@24"));
    let buf = paint(&f);
    let lines = ov::plain(&buf);
    let (_, py, _, ph) = f.pane;
    let pane: Vec<&str> = lines[usize::from(py)..usize::from(py + ph)].iter().map(|l| l.trim_end()).collect();
    assert_eq!(pane.last().copied(), Some(" line 80"), "{pane:#?}");
    assert_eq!(pane[0], format!(" line {}", 81 - ph));
    assert_eq!(buf[(1, py)].fg, Ink::Idx(2).color(), "in colour");
    // Selected elsewhere: dim until its own lands.
    let g = ov::layout(&v, &c, 197, 62, &opts(Some("@12")));
    let gb = paint(&g);
    assert!(ov::plain(&gb)[usize::from(g.pane.1 + g.pane.3 - 1)].contains("line 80"));
    assert_eq!(gb[(1, g.pane.1)].fg, Ink::Pal("surface2").color());
    // No capture: a blank pane.
    c.peek = None;
    let f = lay_c(&v, &c, 197, 62);
    let lines = ov::plain(&paint(&f));
    assert!(lines[usize::from(f.pane.1)..usize::from(f.shelf)].iter().all(|l| l.trim().is_empty()));
    // No agents: says so, never a blank screen.
    let f = lay(&v_of(vec![row("main", 0, "@1", &[("home", "1"), ("space_index", "1")])]), 120, 30);
    assert!(text(&f).contains("no agents running"), "{}", text(&f));
    assert_eq!(f.sel, None);
}

/// [`families`] plus an asking tab child (@18) of @12: @12's card stands in
/// for it.
fn asking_kid() -> Vec<String> {
    let mut rows = families();
    let tmux = [("space_index", "2"), ("space_color", "#94e2d5")];
    rows.push(ag("tmux", 8, "@18", "needs-input", "Kid asks about the merge", 20, &[("child", "@12"), ("detail_kind", "ask"), ("detail", "Merge it?"), tmux[0], tmux[1]]));
    rows
}

/// A card standing in for an asking child: the live pane shows the CHILD's
/// window (where ⏎ goes), and the rail names the child's task.
#[test]
fn the_pane_is_the_window_enter_goes_to() {
    let v = v_of(asking_kid());
    let cap: String = (1..=10).map(|i| format!("\x1b[32mrow {i}\x1b[0m\n")).collect();
    let lines = crate::actions::peek_from_capture(&cap, 10);
    let c = Content { peek: Some(("@18".into(), lines.clone())), ..Content::default() };
    let f = ov::layout(&v, &c, 222, 73, &opts(Some("@12")));
    assert!(f.cols[0].iter().any(|k| k == "@12"), "@12 stands in for its asking kid: {:?}", f.cols);
    assert_eq!(f.peek.as_deref(), Some("@18"));
    let go18 = Target::Go { win: "@18".into(), session: "tmux".into() };
    assert_eq!(hit_of(&f, "@12").target, go18, "the card goes to the child");
    let pane = f.hits.iter().find(|h| h.kind == HitKind::Pane).unwrap();
    assert_eq!(pane.target, go18, "so does the pane");
    let p = model::prepare(&v);
    let kid = p.agents().flat_map(|a| std::iter::once(a).chain(&a.nested)).find(|a| a.window_id == "@18").unwrap();
    let buf = paint(&f);
    let rail = &ov::plain(&buf)[usize::from(f.pane.1 - 1)];
    let root = p.agents().find(|a| a.window_id == "@12").unwrap();
    let after = rail.split_once(&format!("{} ↳ ", root.title)).map(|(_, r)| r).unwrap_or_else(|| panic!("the root, then ↳: {rail}"));
    assert!(after.contains(&format!("{} · tmux · live", kid.kid_title())), "the child's task named: {rail}");
    assert!(rail.contains("· live"), "{rail}");
    // The child's capture is the live one; the parent's is not.
    assert_eq!(buf[(1, f.pane.1)].fg, Ink::Idx(2).color());
    let c = Content { peek: Some(("@12".into(), lines)), ..Content::default() };
    let g = ov::layout(&v, &c, 222, 73, &opts(Some("@12")));
    assert_eq!(paint(&g)[(1, g.pane.1)].fg, Ink::Pal("surface2").color(), "the parent's rows: not this pane");
}

/// A capture that failed for the window shown: its last rows dimmed and
/// the rail says `no pane`, never `live`.
#[test]
fn a_failed_capture_says_no_pane() {
    let v = v_of(families());
    let cap: String = (1..=10).map(|i| format!("\x1b[32mrow {i}\x1b[0m\n")).collect();
    let mut c = Content { peek: Some(("@24".into(), crate::actions::peek_from_capture(&cap, 10))), ..Content::default() };
    let rail = |f: &OFrame| ov::plain(&paint(f))[usize::from(f.pane.1 - 1)].clone();
    let f = lay_c(&v, &c, 197, 62);
    assert!(rail(&f).contains("· live") && !rail(&f).contains("no pane"), "{}", rail(&f));
    c.gone = Some("@24".into());
    let f = lay_c(&v, &c, 197, 62);
    assert!(rail(&f).contains("· no pane") && !rail(&f).contains("· live"), "{}", rail(&f));
    let buf = paint(&f);
    assert!(ov::plain(&buf)[usize::from(f.pane.1)..usize::from(f.shelf)].iter().any(|l| l.contains("row 10")), "the old rows stay");
    assert_eq!(buf[(1, f.pane.1)].fg, Ink::Pal("surface2").color(), "dimmed");
    // Another window gone: this one is still live.
    c.gone = Some("@3".into());
    assert!(rail(&lay_c(&v, &c, 197, 62)).contains("· live"));
}

/// The header's counts are the columns' (needs you = NEEDS YOU, and DONE
/// counted), at every fixture.
#[test]
fn the_header_counts_the_columns() {
    for (name, v) in fixtures() {
        let f = lay(&v, 222, 73);
        let head = text(&f).lines().next().unwrap().to_string();
        let n: Vec<usize> = f.cols.iter().map(Vec::len).collect();
        let want = [(n[1], format!("{} working", n[1])), (n[0], format!("{} need{} you", n[0], if n[0] == 1 { "s" } else { "" })), (n[2], format!("{} done", n[2])), (n[3], format!("{} idle", n[3]))];
        for (k, s) in want {
            assert_eq!(head.contains(&format!("· {s}")), k > 0, "{name}: {s:?} in {head:?}");
        }
        if n[0] == 0 {
            assert!(!head.contains("need"), "{name}: {head}");
        }
    }
    let f = lay(&v_of(families()), 222, 73);
    assert!(text(&f).starts_with(" OVERVIEW · 3 working · 3 need you · 1 done · 6 idle"), "{}", text(&f));
}

/// Input resolves against the frame ON SCREEN, and a card that only just
/// moved under the pointer takes no press.
#[test]
fn input_goes_by_the_frame_on_screen_and_a_moved_card_waits() {
    let here = ("@4", "main");
    let a = lay(&built_of(families(), here, "all", "spaces"), 197, 62);
    // The same day without @12: @2 moves up into its place.
    let gone = |r: &String| r.split('\x1f').any(|f| f == "@12");
    let b = lay(&built_of(families().into_iter().filter(|r| !gone(r)).collect(), here, "all", "spaces"), 197, 62);
    let (h12, h2) = (hit_of(&a, "@12").clone(), hit_of(&b, "@2").clone());
    assert_eq!((h12.x, h12.y), (h2.x, h2.y), "@2 lands where @12 was");
    let t0 = Instant::now();
    let mut shown = Shown::default();
    shown.show(a.clone(), t0);
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(h12.x + 1, h12.y + 1), &shown, t0 + Duration::from_secs(1), &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@12".into(), session: "tmux".into() }]);
    let t1 = t0 + Duration::from_secs(1);
    shown.show(b.clone(), t1);
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(click(h2.x + 1, h2.y + 1), &shown, t1 + Duration::from_millis(100), &mut fx));
    assert!(fx.went.is_empty(), "{:?}", fx.went);
    assert!(nav.act(click(h2.x + 1, h2.y + 1), &shown, t1 + nav::SETTLE + Duration::from_millis(10), &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@2".into(), session: "main".into() }]);
}

/// A frame laid out but never painted does not move the selection: a
/// queued ⏎ acts on what he saw selected.
#[test]
fn a_queued_enter_acts_on_the_selection_drawn() {
    let here = ("@4", "main");
    let a = lay(&built_of(families(), here, "all", "spaces"), 197, 62);
    let mut nav = nav_on(&a);
    let drawn = nav.sel.clone().unwrap();
    let gone = |r: &String| r.split('\x1f').any(|f| f == drawn);
    let b = lay(&built_of(families().into_iter().filter(|r| !gone(r)).collect(), here, "all", "spaces"), 197, 62);
    assert!(hit(&b, &drawn).is_none());
    let (shown, now) = on_screen(&a);
    let mut fx = Fx::default();
    assert!(nav.handle(&[Key::Enter], &shown, now, &mut fx));
    assert!(matches!(&fx.went[..], [Target::Go { win, .. }] if *win == drawn), "{:?}", fx.went);
}

#[test]
fn the_ways_out_and_space_does_nothing() {
    let f = lay(&v_of(families()), 197, 62);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    for keys in [vec![Key::Esc], vec![Key::CtrlC], vec![Key::AltW, Key::Tab]] {
        assert!(nav_on(&f).handle(&keys, &shown, now, &mut fx), "{keys:?} closes");
    }
    let mut nav = nav_on(&f);
    let sel = nav.sel.clone();
    assert!(!nav.act(Key::Char(' '), &shown, now, &mut fx));
    assert_eq!(nav.sel, sel);
    assert!(fx.went.is_empty());
}

#[test]
fn a_failed_jump_says_why_until_the_next_key() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx { fail: Some("pane gone".into()), ..Fx::default() };
    let mut nav = nav_on(&f);
    assert!(!nav.act(Key::Enter, &shown, now, &mut fx), "a failed go stays open");
    assert_eq!(nav.msg.as_deref(), Some("pane gone"));
    let g = ov::layout(&v, &Content::default(), 197, 62, &ov::Opts { msg: nav.msg.clone(), ..ov::Opts::default() });
    assert!(ov::plain(&paint(&g))[0].contains("✕ pane gone"));
    assert!(!nav.act(Key::Down, &shown, now, &mut fx));
    assert_eq!(nav.msg, None, "the next key clears it");
}

/// A paste (a burst of printable keys) selects nothing and goes nowhere;
/// typing one letter still selects.
#[test]
fn a_paste_is_swallowed() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    let Letter::Single(c) = letter_of(&v, "@12") else { panic!("@12 has a single letter") };
    let mut nav = Nav::default();
    nav.sel = Some("@2".into());
    let mut fx = Fx::default();
    let paste: Vec<Key> = format!("{c}{c}x y{c}").chars().map(Key::Char).collect();
    assert!(!nav.handle(&paste, &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@2"));
    assert!(!nav.handle(&[Key::Char(c)], &shown, now + Duration::from_millis(10), &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@2"));
    assert!(fx.went.is_empty());
    assert!(!nav.handle(&[Key::Char(c)], &shown, now + Duration::from_millis(200), &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@12"));
}

/// The shelf: one row, shells, spaces, and PARKED as a count, never a hit.
#[test]
fn the_shelf_is_one_row_and_parked_is_a_count() {
    let v = v_of(three());
    let f = lay(&v, 197, 62);
    assert!(hit(&f, "@901").is_none(), "{:?}", f.hits.iter().map(|h| &h.key).collect::<Vec<_>>());
    assert!(f.letters.iter().all(|(_, t)| !matches!(t, Target::Go { win, .. } if win == "@901")));
    let s = ov::plain(&paint(&f))[usize::from(f.shelf)].clone();
    for w in ["SHELLS", "SPACES", "⌘1 main", "PARKED 1"] {
        assert!(s.contains(w), "{w}: {s}");
    }
    assert!(f.hits.iter().filter(|h| h.kind == HitKind::Chip).all(|h| h.y == f.shelf));
    check_accounting("three", &v, &f);
}

/// The header never cuts: its keys, or at least the way out.
#[test]
fn the_header_fits() {
    for (name, v) in fixtures() {
        for w in [60u16, 120, 197] {
            let l = ov::plain(&paint(&lay(&v, w, 40)))[0].clone();
            assert!(l.trim_end().ends_with("back") || l.contains(" back to "), "{name} {w}: {l}");
            assert!(crate::text::wez::dwidth(&l) <= usize::from(w));
        }
        let l = ov::plain(&paint(&lay(&v, 197, 40)))[0].clone();
        assert!(l.contains("←→↑↓ move · ⇥ next · a-z select · ⏎ go · esc back to main"), "{name}: {l}");
        assert!(!l.contains("peek"));
    }
}

/// Under 100x20: the list, one row per card and shell; ↑ ↓ walk it.
#[test]
fn small_windows_list() {
    let v = v_of(families());
    for (w, h) in [(99, 40), (140, 19), (38, 11)] {
        let f = lay(&v, w, h);
        assert_eq!(f.mode, OMode::List, "{w}x{h}");
        check_accounting("list", &v, &f);
    }
    let f = lay(&v, 99, 40);
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    assert_eq!(nav.sel.as_deref(), Some("@24"));
    nav.act(Key::Down, &shown, now, &mut Fx::default());
    assert_eq!(nav.sel.as_deref(), Some("@3"));
    nav.act(Key::Char(RIGHT), &shown, now, &mut Fx::default());
    assert_eq!(nav.sel.as_deref(), Some("@3"));
    let f = lay(&v, 38, 11);
    assert!(text(&f).contains("more"), "{}", text(&f));
}

#[test]
fn nothing_panics_at_any_size() {
    let vs = [v_of(crowd(8, 9)), built_of(families(), ("@2", "main"), "all", "inbox"), v_of(vec![row("main", 0, "@1", &[("home", "1")])])];
    for v in &vs {
        for (w, h) in [(1, 1), (0, 0), (2, 1), (500, 200), (41, 3), (99, 29), (100, 20), (100, 19), (89, 12), (40, 12), (43, 200), (100, 13)] {
            let f = lay_c(v, &texts(), w, h);
            check_bounds("tiny", &f);
            let _ = paint(&f);
        }
        for w in (1..=260).step_by(29) {
            for h in (1..=80).step_by(13) {
                let f = lay_c(v, &texts(), w, h);
                check_bounds("sweep", &f);
                let _ = paint(&f);
            }
        }
    }
}

/// Hits never overlap (but the kids' chips on the pane's rail) and no key
/// repeats but the selected card's (its card and the pane).
#[test]
fn hits_do_not_overlap_or_repeat() {
    let mut bad = Vec::new();
    for (name, v) in fixtures() {
        for (w, h) in SIZES.into_iter().chain([(300, 22), (100, 200), (143, 40), (99, 30)]) {
            let f = lay_c(&v, &texts(), w, h);
            for (i, a) in f.hits.iter().enumerate() {
                for b in &f.hits[i + 1..] {
                    let meet = a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
                    let inside = |o: &ov::Hit, i: &ov::Hit| i.kind == HitKind::Kid && o.kind == HitKind::Pane && o.contains(i.x, i.y);
                    if meet && !inside(a, b) && !inside(b, a) {
                        bad.push(format!("{name} {w}x{h}: overlap {} {}", a.key, b.key));
                    }
                }
            }
            let mut keys: Vec<&String> = f.hits.iter().filter(|h| h.kind != HitKind::Pane).map(|h| &h.key).collect();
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

/// No control character in what an agent said reaches a cell.
#[test]
fn escapes_never_reach_the_terminal() {
    let v = v_of(families());
    let mut c = Content::default();
    let evil = "ok \x1b]52;c;ZXZpbA==\x07 \x1b[2J\u{9b}31m \x07 end";
    for k in ["@11", "@14", "@22"] {
        c.texts.insert(k.into(), AgentText { final_text: Some(format!("{evil}. {evil}")), last_step: Some(evil.into()) });
    }
    let buf = paint(&lay_c(&v, &c, 197, 62));
    let bad = |ch: char| (ch as u32) < 0x20 || (0x7f..=0x9f).contains(&(ch as u32));
    assert!(buf.content.iter().all(|cell| !cell.symbol().chars().any(bad)));
    let ansi = crate::sidebar::layout::to_ansi(&buf);
    assert!(!ansi.contains("\x1b]") && !ansi.contains('\x07') && !ansi.contains('\u{9b}') && !ansi.contains("\x1b[2J"));
}

/// The opening sentence of the first PROSE paragraph.
#[test]
fn the_opening_sentence() {
    use crate::overview::card::opening;
    assert_eq!(opening("Done. More here.").as_deref(), Some("Done."));
    assert_eq!(opening("# Head\n\n- a\n- b\n  wrapped\n\nThe **fix** is in. Then.").as_deref(), Some("The fix is in."));
    assert_eq!(opening("```\ncode. here\n```\nAfter code. Yes.").as_deref(), Some("After code."));
    assert_eq!(opening("no stop at all").as_deref(), Some("no stop at all"));
    assert_eq!(opening("- only\n- a list"), None);
    assert_eq!(opening("v1.2 shipped. Next.").as_deref(), Some("v1.2 shipped."));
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
        let _ = paint(&f);
        best = best.min(t.elapsed());
        assert!(hit(&f, "@12").is_some());
    }
    eprintln!("overview first frame (families, 197x62, this build): {:.1} ms", best.as_secs_f64() * 1e3);
    assert!(best < Duration::from_millis(100), "{best:?}");
}

/// The insight's text reaches the cards through the feed.
#[test]
fn the_insight_text_reaches_the_cards() {
    let mut v = v_of(families());
    for a in v.spaces.iter_mut().flat_map(|s| s.agents.iter_mut()) {
        if a.window_id == "@14" {
            a.insight = Some(crate::insight::Insight { final_text: Some("Shipped the **fix**. Details follow.".into()), last_step: Some("Editing x.rs".into()), ..Default::default() });
        }
    }
    let tmux = crate::tmux::Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-ov-text-{}", std::process::id()))));
    let mut feed = crate::overview::feed::Feed::bare(tmux, Some(CLIENT.into()), crate::insight::Insights::off());
    let mut c = Content::default();
    feed.content(&v, &mut c);
    assert_eq!(c.texts["@14"].last_step.as_deref(), Some("Editing x.rs"));
    let f = lay_c(&v, &c, 197, 62);
    let r = rows_of(&f, "@14");
    assert!(r[1].contains("Shipped the fix.") && !r[1].contains("Details"), "{r:?}");
}

/// The frames, for a person to look at (writes the review file).
#[test]
#[ignore]
fn overview_frames_for_review() {
    let out = std::env::var("OVERVIEW_FRAMES").unwrap_or_else(|_| "/private/tmp/claude-501/s/412011989078/scratchpad/board-frames.txt".into());
    let mut s = String::new();
    let sets: Vec<(&str, ViewModel)> = vec![("families", v_of(families())), ("three desk tabs", v_of(three())), ("crowd: 8 more spaces of 9", v_of(crowd(8, 9))), ("calm(12)", v_of(calm(12)))];
    let mut c = texts();
    let cap = "\x1b[1m● Bash(cargo test)\x1b[0m\n  ⎿ running 412 tests\n  test overview::board ... \x1b[32mok\x1b[0m\n\n> make the shelf denser\n";
    c.peek = Some(("@24".into(), crate::actions::peek_from_capture(cap, 50)));
    for (name, v) in &sets {
        for (w, h) in [(222, 73), (140, 40), (120, 40), (99, 30)] {
            let f = lay_c(v, &c, w, h);
            s.push_str(&format!("==== {name} · {w}x{h} · {:?} · selected {:?}\n", f.mode, f.sel));
            for l in ov::plain(&paint(&f)) {
                s.push_str(l.trim_end());
                s.push('\n');
            }
            s.push('\n');
        }
    }
    std::fs::write(&out, s).expect("write the frames");
}

/// A KEPT tab changes nothing on the board: the same columns, cards and
/// order (and the same painted frame) with `@agent_kept` on some agents
/// (an idle one, a working one, one asking for days) as without, a pin
/// beside them included.
#[test]
fn kept_tabs_change_nothing_on_the_board() {
    let plain = families();
    let with = |rows: &[String], set: &[(&str, &str)]| -> Vec<String> {
        let at = crate::tmux::FIELDS.iter().position(|f| *f == "kept").unwrap();
        rows.iter()
            .map(|r| {
                let mut f: Vec<String> = r.split('\x1f').map(String::from).collect();
                if let Some((_, v)) = set.iter().find(|(w, _)| f.len() == crate::tmux::FIELDS.len() && f[2] == *w) {
                    f[at] = v.to_string();
                }
                f.join("\x1f")
            })
            .collect()
    };
    let old = (NOW - 5 * 86_400).to_string();
    let kept = with(&plain, &[("@4", "999000"), ("@12", "999500"), ("@21", old.as_str())]);
    let (a, b) = (v_of(plain), v_of(kept));
    assert!(b.agents().any(|x| x.is_kept()), "the fixture keeps something");
    let (pa, pb) = (model::prepare(&a), model::prepare(&b));
    let ids = |p: &ViewModel| {
        let bd = model::board(p, bo(p));
        bd.cols.iter().map(|c| c.iter().map(|t| t.agent.window_id.clone()).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    assert_eq!(ids(&pa), ids(&pb));
    for (w, h) in SIZES {
        assert_eq!(text(&lay(&a, w, h)), text(&lay(&b, w, h)), "{w}x{h}");
    }
}
