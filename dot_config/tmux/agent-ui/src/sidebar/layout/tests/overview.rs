//! THE OVERVIEW (`crate::overview`, ⌥W ⇥): THE DECK. WORKING cards in a
//! grid, NEEDS YOU in a lane of its own, the most urgent on a NEXT MOVE
//! banner, a landing strip of who lands when, DONE and IDLE one line each;
//! each card its state rule, letter, logo, title, words, bar, ETR and %,
//! its working children. Shapes have a picture layer over glyphs that
//! stand alone. Never a pane's contents, never a shell. Every agent
//! reachable exactly once (a card, a kid row, a chip, a `+N`, or counted);
//! the keys (a paste swallowed); nothing panics.

use super::desk::{many, three};
use super::inbox::{ag, built_of, inbox_rows, report};
use super::*;
use crate::insight::AgentText;
use crate::menu::keys::{Key, Mouse};
use crate::menu::letters::Letter;
use crate::overview::feed::Content;
use crate::overview::model;
use crate::overview::nav::{self, Nav, Shown};
use crate::overview::pics::{self, Pic};
use crate::overview::render::{self as ov, Frame as OFrame, HitKind};
use crate::overview::strip;
use crate::review::view::{LEFT, RIGHT};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The sizes the popup is opened at, and smaller ones.
const SIZES: [(u16, u16); 6] = [(197, 62), (222, 73), (140, 40), (120, 40), (100, 30), (60, 24)];

/// The inbox fixture plus a family in tmux (@16 working at 40% and @17
/// idle, kids of @12), a second asking agent, a failed one and a done one
/// in school.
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
/// on top of [`many`]'s desk.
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

/// One space of `working` running agents (the first with an idle kid) and
/// `idle` idle ones.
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

/// One working parent (@500) with `n` working kids.
fn brood(n: usize) -> Vec<String> {
    let sp = [("space_index", "1"), ("space_color", "#b4befe")];
    let r = report(50, 10);
    let mut rows = vec![row("main", 0, "@1", &[("home", "1"), sp[0], sp[1]]), ag("main", 1, "@500", "running", "Parent", 600, &[("progress", &r), sp[0], sp[1]])];
    for k in 0..n {
        rows.push(ag("main", 2 + k as u32, &format!("@{}", 510 + k), "running", &format!("kid task {k}"), 60, &[("child", "@500"), ("progress", &r), sp[0], sp[1]]));
    }
    rows
}

fn v_of(rows: Vec<String>) -> ViewModel {
    built_of(rows, ("@2", "main"), "all", "spaces")
}

/// Every fixture: (name, view).
fn fixtures() -> Vec<(String, ViewModel)> {
    let sets: Vec<(&str, Vec<String>)> = vec![
        ("inbox", inbox_rows()),
        ("three", three()),
        ("families", families()),
        ("many5", many(5)),
        ("many14", many(14)),
        ("crowd", crowd(8, 9)),
        ("calm", calm(4)),
        ("calm30", calm(30)),
        ("tabs", tabs(1, 8)),
        ("tabs30", tabs(30, 2)),
        ("brood", brood(6)),
        ("asking kid", asking_kid()),
    ];
    let mut out: Vec<(String, ViewModel)> = sets.into_iter().map(|(n, r)| (n.to_string(), v_of(r))).collect();
    out.push(("families/inbox-view".into(), built_of(families(), ("@2", "main"), "all", "inbox")));
    out.push(("families/scoped".into(), built_of(families(), ("@2", "main"), "space", "spaces")));
    out
}

/// What the transcripts say: @25 a final message of two sentences, @11 a
/// last step and no label, @22 a final message that leads with a list.
fn texts() -> Content {
    let mut c = Content::default();
    let fin = |s: &str| AgentText { final_text: Some(s.into()), last_step: None };
    c.texts.insert("@25".into(), fin("The essay is in. The second sentence never shows."));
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

/// A hit's rows on screen, as plain text.
fn rows_of(f: &OFrame, key: &str) -> Vec<String> {
    let h = hit_of(f, key);
    let lines = ov::plain(&paint(f));
    (h.y..h.y + h.h).map(|y| lines[usize::from(y)].chars().skip(usize::from(h.x)).take(usize::from(h.w)).collect()).collect()
}

/// Every agent exactly once (a card, a kid row, a chip, `+N`, or counted),
/// nobody else: no shell.
fn check_accounting(name: &str, v: &ViewModel, f: &OFrame) {
    let p = model::prepare(v);
    let want: BTreeMap<String, usize> = want(&p).into_iter().map(|(_, w)| (w, 1)).collect();
    let mut got: BTreeMap<String, usize> = BTreeMap::new();
    for c in &f.covers {
        *got.entry(c.1.clone()).or_default() += 1;
    }
    assert_eq!(got, want, "{name} {}x{}:\n{}", f.width, f.height, text(f));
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

/// Every AGENT of a PREPARED view, keyed as the frame's covers are: every
/// agent of every space, every pin, every desk tab, every parked row, and
/// the kids riding on any of them. Never a shell.
fn want(vm: &ViewModel) -> Vec<(String, String)> {
    let mut roots: Vec<&crate::view::Agent> = Vec::new();
    for sp in crate::bands::all_groups(vm) {
        roots.extend(sp.agents.iter().filter(|a| !a.state.is_empty()));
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
    hit(f, win).unwrap_or_else(|| panic!("{win} not a hit: {:?}\n{}", f.hits.iter().map(|h| &h.key).collect::<Vec<_>>(), text(f)))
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

/// `rows` with `id`'s `@agent_progress_eta` set to `at`.
fn with_eta(rows: &mut [String], id: &str, at: i64) {
    let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some(id)).unwrap();
    let mut c: Vec<String> = rows[i].split('\x1f').map(String::from).collect();
    let k = crate::tmux::FIELDS.iter().position(|f| *f == "progress_eta").unwrap();
    c[k] = at.to_string();
    rows[i] = c.join("\x1f");
}

/// The y of the line holding `s` (its first).
fn y_of(f: &OFrame, s: &str) -> usize {
    ov::plain(&paint(f)).iter().position(|l| l.contains(s)).unwrap_or_else(|| panic!("{s:?} not drawn:\n{}", text(f)))
}

/// `rows` with ETRs: @2 in 12 m, @11 in 2 m (it has no report: no ETR
/// shows), @12 in 90 m (past the axis: `1h+`), kid @16 in 5 m.
fn timed() -> ViewModel {
    let mut rows = families();
    with_eta(&mut rows, "@2", NOW + 720);
    with_eta(&mut rows, "@12", NOW + 5400);
    with_eta(&mut rows, "@16", NOW + 300);
    v_of(rows)
}

fn lane_of(f: &OFrame, b: ov::Band) -> &ov::Lane {
    f.lanes.iter().find(|l| l.band == b).unwrap_or_else(|| panic!("no {b:?} band:\n{}", text(f)))
}

/// A realistic day in one space: `w` working agents (a label, a report, an
/// ETR each; the first with a working kid and an idle one) and `i` idle
/// ones, each with a reply; their words as the insight has them.
fn day(w: usize, i: usize) -> (ViewModel, Content) {
    let sp = [("space_index", "1"), ("space_color", "#b4befe")];
    let mut rows = vec![row("main", 0, "@1", &[("home", "1"), sp[0], sp[1]])];
    let jobs = [
        ("Overview rework", "fitting the cards to the panel"),
        ("Lecture 12 notes", "writing section 3 on eigenvalues"),
        ("Seed review", "re-running the progress tests"),
        ("Problem set 7", "checking 4b against the key"),
        ("Landing strip", "smoothing the dots"),
        ("Sidebar ETR", "wiring the seed into the rail"),
        ("Inbox triage", "sorting the CS35L threads"),
        ("Laundry prices", "scraping the building pages"),
        ("Resume pass", "tightening the project bullets"),
        ("Deck layout", "measuring the blank rows"),
    ];
    let mut k = 1u32;
    for n in 0..w {
        let id = format!("@{}", 300 + n);
        let (title, label) = jobs[n % jobs.len()];
        let rep = format!("{} {} 0 - {label}", 10 + (n * 17) % 85, NOW - 20);
        rows.push(ag("main", k, &id, "running", title, 60 * (n as i64 + 2), &[("progress", &rep), sp[0], sp[1]]));
        with_eta(&mut rows, &id, NOW + 90 + 420 * n as i64);
        k += 1;
    }
    if w > 0 {
        let rep = format!("40 {} 0 - linting", NOW - 30);
        rows.push(ag("main", k, "@390", "running", "lint the deck", 60, &[("child", "@300"), ("progress", &rep), sp[0], sp[1]]));
        with_eta(&mut rows, "@390", NOW + 200);
        rows.push(ag("main", k + 1, "@391", "idle", "map the keys", 300, &[("child", "@300"), sp[0], sp[1]]));
        k += 2;
    }
    let mut c = Content::default();
    let said = [
        "The essay is in and the citations are checked. Two sources were swapped for newer editions.",
        "Rendering is fixed for the scanned pages; the old cache is gone.",
        "Practice exam 2 is graded: 3 left to review, all on recursion.",
        "SVD is no longer on the 33A final. Raamesh sent a coverage update at 11:32.",
        "The desk email card is back on version 3, the one you sent.",
        "I sent Conor the writeup and the PDF; both show as delivered.",
    ];
    for n in 0..i {
        let id = format!("@{}", 400 + n);
        rows.push(ag("main", k, &id, "idle", &format!("Idle task {n}"), 600 * (n as i64 + 1), &[sp[0], sp[1]]));
        c.texts.insert(id, AgentText { final_text: Some(said[n % said.len()].into()), last_step: None });
        k += 1;
    }
    (v_of(rows), c)
}

/// The longest run of blank rows between the header and the keys.
fn blank_run(f: &OFrame) -> usize {
    let lines = ov::plain(&paint(f));
    let (mut best, mut run) = (0, 0);
    for l in &lines[1..lines.len().saturating_sub(1)] {
        run = if l.trim().is_empty() { run + 1 } else { 0 };
        best = best.max(run);
    }
    best
}

/// The cards drawn, row by row on screen: (y, [x...]).
fn card_rows(f: &OFrame, b: ov::Band) -> Vec<(u16, Vec<u16>)> {
    let li = f.lanes.iter().position(|l| l.band == b).unwrap();
    let mut rows: Vec<(u16, Vec<u16>)> = Vec::new();
    for s in f.grid.iter().filter(|s| s.lane == li) {
        if let Some(h) = f.hits.iter().find(|h| h.key == s.key && h.kind == HitKind::Card) {
            match rows.iter_mut().find(|r| r.0 == h.y) {
                Some(r) => r.1.push(h.x),
                None => rows.push((h.y, vec![h.x])),
            }
        }
    }
    rows
}

/// THE DECK at the popup's real size: one grid of every card that needs
/// him or works, NEEDS YOU first, under one label row; the landing strip
/// and the NEXT MOVE banner above; the finished and idle ones as short
/// cards in the low band (DONE first); the keys. ⇥ walks the main band row
/// by row, then the low band.
#[test]
fn the_deck_at_197_by_62() {
    let v = timed();
    let f = lay_c(&v, &texts(), 197, 62);
    let (mn, lo) = (lane_of(&f, ov::Band::Main).clone(), lane_of(&f, ov::Band::Low).clone());
    assert_eq!((mn.x, mn.w, mn.cols, mn.rows), (2, 193, 3, 2), "{}", text(&f));
    assert!(lo.y > mn.y + mn.h - 1 && lo.x == 2, "{lo:?} {mn:?}");
    assert_eq!(&f.order[..6], ["@24", "@3", "@23", "@12", "@2", "@11"]);
    assert_eq!(&f.order[6..], ["@25", "@14", "@22", "@5", "@4", "@13", "@21"]);
    let lines = ov::plain(&paint(&f));
    let hy = usize::from(mn.y);
    assert!(lines[hy].contains("◉ NEEDS YOU  3") && lines[hy].contains("◐ WORKING  3"), "{}", lines[hy]);
    assert!(lines[usize::from(lo.y)].contains("✓ DONE  1") && lines[usize::from(lo.y)].contains("○ IDLE  6"), "{}", lines[usize::from(lo.y)]);
    // Three by two, filling the band.
    let rs = card_rows(&f, ov::Band::Main);
    assert_eq!(rs.iter().map(|r| r.1.len()).collect::<Vec<_>>(), [3, 3], "{}", text(&f));
    let (a, b) = (hit_of(&f, "@24"), hit_of(&f, "@3"));
    assert_eq!((a.x, a.y, b.x), (2, mn.y + 1, 2 + a.w + 2));
    // The strip, the banner, the foot.
    let at = |s: &str| y_of(&f, s);
    assert!(at("LANDING") < at("NEXT MOVE") && at("NEXT MOVE") < hy, "{}", text(&f));
    assert!(lines[at("NEXT MOVE")].contains("Broken build failed: “3 tests failed in render.rs”"), "{}", lines[at("NEXT MOVE")]);
    assert!(lines[at("NEXT MOVE") + 1].contains("school · failed") && lines[at("NEXT MOVE") + 1].contains("+2 more need you"), "{}", lines[at("NEXT MOVE") + 1]);
    assert!(lines[usize::from(f.height) - 1].contains("esc close"));
    // The done one and the idle ones: cards, the reply's opening.
    for k in ["@25", "@14", "@22", "@5", "@4", "@13", "@21"] {
        assert_eq!(hit_of(&f, k).kind, HitKind::Card, "{k}: a card");
    }
    assert!(rows_of(&f, "@25").concat().contains("The essay is in."), "{:?}", rows_of(&f, "@25"));
    assert!(blank_run(&f) <= 1, "{}", text(&f));
    check_accounting("deck", &v, &f);
    check_bounds("deck", &f);
}

/// THE GRID: one card wide, two side by side, three or four two by two (a
/// short last row's card the wider), five or six three by two; every card
/// of a row the row's height; no blank band past a row between cards.
#[test]
fn the_grid_fits_the_count() {
    let want: [(usize, &[usize]); 6] = [(1, &[1]), (2, &[2]), (3, &[2, 1]), (4, &[2, 2]), (5, &[3, 2]), (6, &[3, 3])];
    for (n, shape) in want {
        let (v, c) = day(n, 0);
        let f = lay_c(&v, &c, 150, 30);
        let rs = card_rows(&f, ov::Band::Main);
        assert_eq!(rs.iter().map(|r| r.1.len()).collect::<Vec<_>>(), shape, "{n}:\n{}", text(&f));
        // A short row's cards share its whole width.
        let lane = lane_of(&f, ov::Band::Main);
        for (y, xs) in &rs {
            let last = f.hits.iter().filter(|h| h.kind == HitKind::Card && h.y == *y).map(|h| h.x + h.w).max().unwrap();
            assert_eq!((xs[0], last), (lane.x, lane.x + lane.w), "{n}: row at {y}");
        }
        assert!(blank_run(&f) <= 1, "{n}:\n{}", text(&f));
    }
    // One card at the popup's size: one wide card, the whole band tall.
    let (v, c) = day(1, 0);
    let f = lay_c(&v, &c, 200, 50);
    let h = hit_of(&f, "@300");
    assert_eq!(h.w, 196, "{}", text(&f));
    assert!(h.y + 20 < f.height, "{}", text(&f));
    // Tall and narrow: six two by three.
    let (v, c) = day(6, 0);
    let f = lay_c(&v, &c, 90, 60);
    assert_eq!(card_rows(&f, ov::Band::Main).iter().map(|r| r.1.len()).collect::<Vec<_>>(), [2, 2, 2], "{}", text(&f));
}

/// No dead rows: at the popup's usual sizes, for the usual counts, no run
/// of blank rows taller than two between the header and the keys.
#[test]
fn no_blank_bands() {
    let mut bad = Vec::new();
    let sets: Vec<(String, (ViewModel, Content))> = [(1, 0), (2, 0), (4, 0), (6, 0), (4, 4), (0, 6), (1, 9), (6, 6), (10, 2)].iter().map(|&(w, i)| (format!("{w}w+{i}i"), day(w, i))).collect();
    for (name, (v, c)) in &sets {
        for (w, h) in [(120, 22), (150, 30), (200, 50), (80, 20), (197, 62)] {
            let f = lay_c(v, c, w, h);
            check_bounds(name, &f);
            check_accounting(name, v, &f);
            if blank_run(&f) > 2 {
                bad.push(format!("{name} {w}x{h}:\n{}", text(&f)));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}

/// Four working and four idle: the working ones two by two at their full
/// height in the main band, the idle ones a row of short cards under them
/// (the start of the reply, its age); nothing folds.
#[test]
fn working_and_idle_share_the_panel() {
    let (v, c) = day(4, 4);
    for (w, h) in [(150, 30), (120, 22), (200, 50)] {
        let f = lay_c(&v, &c, w, h);
        assert_eq!(card_rows(&f, ov::Band::Main).iter().map(|r| r.1.len()).collect::<Vec<_>>(), [2, 2], "{w}x{h}:\n{}", text(&f));
        assert_eq!(f.hits.iter().filter(|h| h.kind == HitKind::Chip).count(), 0, "{w}x{h}:\n{}", text(&f));
        for k in ["@400", "@401", "@402", "@403"] {
            let r = rows_of(&f, k);
            assert!(r.len() >= 2 && r[0].contains("idle"), "{w}x{h} {k}: {r:?}");
        }
        assert!(rows_of(&f, "@400").concat().contains("The essay is in"), "{w}x{h}: {:?}", rows_of(&f, "@400"));
        // A working card in full: its title, its words, its bar.
        let r = rows_of(&f, "@301");
        assert!(r[1].contains("Lecture 12 notes") && r[2].contains("writing section 3") && r.iter().any(|l| l.contains('▰')), "{w}x{h}: {r:?}");
    }
    // Nothing working: the idle cards take the grid, taller, the reply wrapped.
    let (v, c) = day(0, 6);
    let f = lay_c(&v, &c, 150, 30);
    assert!(f.lanes.iter().all(|l| l.band == ov::Band::Low) && !text(&f).contains("LANDING"), "{}", text(&f));
    assert_eq!(card_rows(&f, ov::Band::Low).iter().map(|r| r.1.len()).sum::<usize>(), 6, "{}", text(&f));
    let r = rows_of(&f, "@400");
    assert!(r.len() >= 4 && r[2].contains("The essay is in") && r[3].contains("checked"), "{r:?}");
}

/// Twelve agents: the cards shrink to their compact form first (letter,
/// logo and title on one row, the words, the bar), then the oldest idle
/// ones fold into a row of chips (`+N`, each a letter or a click away).
#[test]
fn twelve_agents_overflow_to_compact_then_chips() {
    let (v, c) = day(6, 6);
    // Room: every one a card.
    let f = lay_c(&v, &c, 200, 50);
    assert_eq!(f.order.len(), 12, "{}", text(&f));
    // Less: compact main cards, the idle ones still (short) cards.
    let f = lay_c(&v, &c, 120, 18);
    let h = hit_of(&f, "@301");
    let r = rows_of(&f, "@301");
    assert!(h.h == 3 && r[0].contains("Lecture 12 notes") && r[1].contains("writing section 3") && r[2].contains('▰'), "{r:?}\n{}", text(&f));
    assert_eq!(f.order.len(), 12, "{}", text(&f));
    // Less still: the idle ones fold into chips.
    let (v, c) = day(10, 2);
    let f = lay_c(&v, &c, 120, 22);
    let chips: Vec<&str> = f.hits.iter().filter(|h| h.kind == HitKind::Chip).map(|h| h.key.as_str()).collect();
    assert!(!chips.is_empty() && f.order.len() + chips.len() == 12, "{chips:?}\n{}", text(&f));
    let cards: Vec<u16> = f.hits.iter().filter(|h| h.kind == HitKind::Card).map(|h| h.h).collect();
    assert!(cards.iter().all(|&h| h <= 4) && cards.contains(&3), "compact: {cards:?}\n{}", text(&f));
    // A row at a time, the oldest first: the newest stay cards.
    let (v2, c2) = day(9, 6);
    let g = lay_c(&v2, &c2, 120, 20);
    let chips: Vec<&str> = g.hits.iter().filter(|h| h.kind == HitKind::Chip).map(|h| h.key.as_str()).collect();
    assert_eq!(chips, ["@403", "@404", "@405"], "{}", text(&g));
    assert!(text(&g).contains("+3 more"), "{}", text(&g));
    assert_eq!(hit_of(&g, "@400").kind, HitKind::Card);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let ch = f.hits.iter().find(|h| h.kind == HitKind::Chip).unwrap().clone();
    assert!(Nav::default().act(click(ch.x, ch.y), &shown, now, &mut fx));
    assert_eq!(fx.went.len(), 1);
    check_accounting("twelve", &v, &f);
}

/// A working card: the meta line (letter, the 3-cell logo, its space; its
/// age), the title, what it is doing, the progress row (a bar to its %, its
/// ETR and % on the right, in the sidebar's inks).
#[test]
fn a_working_card() {
    let v = timed();
    let f = lay_c(&v, &texts(), 132, 40);
    let r = rows_of(&f, "@2");
    let Letter::Single(c) = letter_of(&v, "@2") else { panic!("@2 a single letter") };
    assert!(r[0].contains(&format!("▎ {c}  ")) && r[0].contains("main") && r[0].trim_end().ends_with("5m"), "{r:?}");
    assert!(r[1].contains("Agent collaboration") && r[2].contains("running tests"), "{r:?}");
    assert!(bar_row(&r).trim_end().ends_with("~12m   80%"), "{r:?}");
    // No label: the last step. No ETR: `--`, never a blank.
    assert!(rows_of(&f, "@11")[2].contains("Running cargo test"), "{:?}", rows_of(&f, "@11"));
    assert!(bar_row(&rows_of(&f, "@11")).trim_end().ends_with("--    ?%"), "{:?}", rows_of(&f, "@11"));
    let kid = f.hits.iter().find(|k| k.key == "@16").unwrap();
    assert!(ov::plain(&paint(&f))[usize::from(kid.y)].contains("~5m  40%"));
    let g = lay(&v_of(families()), 132, 40);
    let kid = g.hits.iter().find(|k| k.key == "@16").unwrap();
    let kl: String = ov::plain(&paint(&g))[usize::from(kid.y)].chars().skip(usize::from(kid.x)).take(usize::from(kid.w)).collect();
    assert!(kl.trim_end().ends_with("--  40%"), "a kid without an ETR: {kl}");
    let buf = paint(&f);
    let h = hit_of(&f, "@2");
    let by = h.y + bar_at(&rows_of(&f, "@2")) as u16;
    let line = &ov::plain(&buf)[usize::from(by)];
    let x = line[..line.find('▰').unwrap()].chars().count() as u16;
    assert_eq!(buf[(x, by)].fg, Ink::Pal(crate::sidebar::layout::pct_ink(crate::progress::Cell::Fresh(80), "overlay2").0).color());
    assert_eq!(buf[(h.x, h.y)].symbol(), "▎");
    assert_eq!(buf[(h.x, h.y)].fg, Ink::Pal("blue").color(), "the rule in working's colour");
    // Over its deadline: `+1m`.
    let mut rows = families();
    with_eta(&mut rows, "@2", NOW - 15);
    let f = lay(&v_of(rows), 132, 40);
    assert!(bar_row(&rows_of(&f, "@2")).contains("+1m"), "{:?}", rows_of(&f, "@2"));
}

/// Where a card's progress row is (its row cells start with the rule and a
/// bar or, too narrow for one, end with a %).
fn bar_at(r: &[String]) -> usize {
    r.iter().position(|l| l.contains('▰') || l.contains('▱')).unwrap_or_else(|| panic!("no progress row: {r:?}"))
}

fn bar_row(r: &[String]) -> &str {
    &r[bar_at(r)]
}

/// The progress row sits right under the words, and the cards of a row
/// pad their words to one height so their bars line up; a tall card's
/// words wrap (to three lines), then a second source (the blurb) shows.
#[test]
fn the_bars_line_up_and_the_words_wrap() {
    let (v, c) = day(2, 0);
    let f = lay_c(&v, &c, 150, 30);
    let (a, b) = (hit_of(&f, "@300"), hit_of(&f, "@301"));
    assert_eq!(a.y, b.y);
    assert_eq!(bar_at(&rows_of(&f, "@300")), bar_at(&rows_of(&f, "@301")), "{}", text(&f));
    let mut rows = families();
    let long = "reading every overview test and rewriting the ones that measured the old lanes so they measure the grid";
    let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some("@2")).unwrap();
    rows[i] = rows[i].replace("running tests", long);
    let v = v_of(rows);
    let f = ov::layout(&v, &Content::default(), 100, 40, &opts(Some("@2")));
    let r = rows_of(&f, "@2");
    let at = bar_at(&r);
    assert!(at >= 4 && r[2].contains("reading every") && r[3].contains("the ones"), "{r:?}\n{}", text(&f));
}

/// A SEEDED working card (no report yet, agent-time's ETR, the seed mark):
/// its progress row draws the ETR and the estimate `~33%` in the dim ink, a
/// bar to it; on the landing strip it lands like any ETR. Its first report:
/// the reported number.
#[test]
fn a_seeded_working_card() {
    let mut rows = families();
    let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some("@11")).unwrap();
    let mut c: Vec<String> = rows[i].split('\x1f').map(String::from).collect();
    let k = |f: &str| crate::tmux::FIELDS.iter().position(|x| *x == f).unwrap();
    c[k("progress")] = format!("0 {} 0 -", NOW - 240);
    c[k("progress_eta")] = (NOW + 480).to_string();
    c[k("progress_seed")] = "1".into();
    rows[i] = c.join("\x1f");
    let v = v_of(rows.clone());
    let f = lay_c(&v, &texts(), 132, 40);
    let r = rows_of(&f, "@11");
    assert!(bar_row(&r).contains('▰') && bar_row(&r).trim_end().ends_with("~8m  ~33%"), "{r:?}");
    let buf = paint(&f);
    let h = hit_of(&f, "@11");
    let by = h.y + bar_at(&r) as u16;
    let line = &ov::plain(&buf)[usize::from(by)];
    // (The card's last cell of the % on screen: the row cut at the card.)
    let end = (usize::from(h.x) + usize::from(h.w) - 2) as u16;
    assert!(line.chars().nth(usize::from(end)) == Some('%'), "{line:?}");
    assert_eq!(buf[(end, by)].fg, Ink::Pal("overlay2").color(), "the estimate in the dim ink: {line:?}");
    let a = v.agents().find(|a| a.window_id == "@11").unwrap();
    let s = crate::overview::card::stat(a, NOW as f64).unwrap();
    assert_eq!((s.done, s.pct.text.as_str(), s.etr.map(|e| e.text)), (Some(330), "~33%", Some("  ~8m".to_string())));
    assert!(text(&f).contains("LANDING"), "{}", text(&f));
    // Its first report: the reported number (` 20%`), no `~`.
    c[k("progress")] = format!("20 {} 0 - wiring", NOW - 5);
    c[k("progress_seed")] = String::new();
    rows[i] = c.join("\x1f");
    let f = lay_c(&v_of(rows), &texts(), 132, 40);
    assert!(bar_row(&rows_of(&f, "@11")).trim_end().ends_with("~8m   20%"), "{:?}", rows_of(&f, "@11"));
}

/// NEEDS YOU cards: `waiting 2m` (`failed`) on the meta line in its
/// colour, the title, an inset box of its colour with ASKS YOU (FAILED) and
/// the question (the reason); no %.
#[test]
fn needs_you_cards() {
    let v = v_of(families());
    let f = lay_c(&v, &texts(), 132, 40);
    let r = |k: &str| rows_of(&f, k);
    assert!(r("@3")[0].trim_end().ends_with("waiting 2m") && r("@3")[2].contains("ASKS YOU") && r("@3")[3].contains("Which deck?"), "{:?}", r("@3"));
    assert!(r("@24")[0].contains("failed") && r("@24")[2].contains("FAILED") && r("@24")[3].contains("3 tests failed in render.rs"), "{:?}", r("@24"));
    assert!(!r("@3").concat().contains('%'));
    let buf = paint(&f);
    let h = hit_of(&f, "@3");
    assert_eq!(buf[(h.x, h.y)].fg, Ink::Pal("yellow").color());
    assert_eq!(buf[(h.x + 3, h.y + 2)].bg, Ink::Mix("yellow", 12).color(), "the inset's tint");
    assert_eq!(buf[(h.x + 3, h.y + 1)].bg, Ink::Pal(crate::overview::card::CARD_BG).color());
    let t = text(&f);
    assert!(!t.contains("You:") && !t.contains("second sentence") && !t.contains("# Notes"), "{t}");
}

/// Children ride on their card, under its progress row: a row each for
/// those working or asking (glyph, task, a mini bar, ETR, %), then, with
/// room, the idle ones (their state and age); short of room the rest
/// counted (`+N more · 1 idle`). A kid's row goes to the kid.
#[test]
fn children_fold_under_their_card() {
    let v = timed();
    let f = lay(&v, 197, 62);
    let h = hit_of(&f, "@12");
    let lines = ov::plain(&paint(&f));
    assert!(lines[usize::from(h.y)].contains("↳ 1/2 · 3m"), "{}", lines[usize::from(h.y)]);
    let kid = f.hits.iter().find(|k| k.key == "@16").expect("@16's row");
    let bar = bar_at(&rows_of(&f, "@12")) as u16;
    assert_eq!((kid.kind, kid.y), (HitKind::Kid, h.y + bar + 1), "{}", text(&f));
    assert_eq!(h.h, bar + 1, "the card's hit stops at its kids");
    let kr = &lines[usize::from(kid.y)];
    assert!(kr.contains("↳ ◐ kid one") && kr.contains("▰▰▰") && kr.contains("~5m") && kr.contains("40%"), "{kr}");
    // Room: the idle kid's own row, its state and age.
    let k2 = f.hits.iter().find(|k| k.key == "@17").expect("@17's row");
    assert!(k2.y == kid.y + 1 && lines[usize::from(k2.y)].contains("kid two") && lines[usize::from(k2.y)].contains("idle 5m"), "{}", text(&f));
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(kid.x + 3, kid.y), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@16".into(), session: "tmux".into() }]);
    // Six working kids, a short panel: the busy first, the rest counted.
    let v = v_of(brood(6));
    let f = lay(&v, 132, 10);
    let h = hit_of(&f, "@500");
    let lines = ov::plain(&paint(&f));
    let bar = usize::from(h.y + h.h) - 1;
    assert!(lines[bar].contains('▰'), "{}", text(&f));
    assert!(lines[bar + 1].contains("kid task 0") && text(&f).contains("↳ +"), "{}", text(&f));
    // Room for all six: a row each; all on the card's ground.
    let f = lay(&v, 132, 40);
    let h = hit_of(&f, "@500");
    let lines = ov::plain(&paint(&f));
    for i in 0..6 {
        assert!(lines[usize::from(h.y + h.h) + i].contains(&format!("kid task {i}")), "{}", text(&f));
    }
    let buf = paint(&f);
    for dy in 0..h.h + 6 {
        assert_eq!(buf[(h.x + 3, h.y + dy)].bg, Ink::Pal(crate::overview::card::LIFT_BG).color(), "row {dy} on the (selected) card's ground");
    }
    check_accounting("brood", &v, &f);
}

/// A card standing in for an asking child sits in NEEDS YOU with the
/// child's question; ⏎ goes to the child; the child's row says so.
#[test]
fn an_asking_child_raises_its_card() {
    let v = v_of(asking_kid());
    let f = ov::layout(&v, &Content::default(), 132, 40, &opts(Some("@12")));
    assert_eq!(f.slot("@12").map(|s| f.lanes[s.lane].band), Some(ov::Band::Main), "{}", text(&f));
    assert!(f.place("@12") < f.place("@2"), "needs you first: {:?}", f.order);
    let h = hit_of(&f, "@12");
    assert_eq!(h.target, Target::Go { win: "@18".into(), session: "tmux".into() }, "the card goes to the child");
    let r = rows_of(&f, "@12");
    assert!(r[2].contains("ASKS YOU") && r[3].contains("Merge it?"), "{r:?}");
    let kid = f.hits.iter().find(|k| k.key == "@18").expect("@18's row");
    assert!(ov::plain(&paint(&f))[usize::from(kid.y)].contains("needs you"));
}

/// [`families`] plus an asking tab child (@18) of @12.
fn asking_kid() -> Vec<String> {
    let mut rows = families();
    let tmux = [("space_index", "2"), ("space_color", "#94e2d5")];
    rows.push(ag("tmux", 8, "@18", "needs-input", "Kid asks about the merge", 20, &[("child", "@12"), ("detail_kind", "ask"), ("detail", "Merge it?"), tmux[0], tmux[1]]));
    rows
}

/// The landing strip: each working agent's letter under its dot at its
/// ETR's place on the log-ish axis; later than an hour at the end (`1h+`);
/// no ETR in the gutter; the axis picture's dots at the same places.
#[test]
fn the_landing_strip() {
    let v = timed();
    let f = lay(&v, 197, 62);
    let lines = ov::plain(&paint(&f));
    let y = y_of(&f, "LANDING");
    let (x0, n) = (2 + ov::GUTTER, 193 - ov::GUTTER);
    assert!(lines[y].contains("now") && lines[y].contains("5m") && lines[y].contains("15m") && lines[y].trim_end().ends_with("1h+"), "{}", lines[y]);
    let col = |mins: f64| usize::from(x0 + strip::cell(strip::per_mille(mins), n));
    let letter = |w: &str| match letter_of(&v, w) {
        Letter::Single(c) => c,
        l => panic!("{l:?}"),
    };
    let axis: Vec<char> = lines[y + 1].chars().collect();
    let lets: Vec<char> = lines[y + 2].chars().collect();
    assert_eq!((axis[col(12.0)], lets[col(12.0)]), ('●', letter("@2")), "{}\n{}", lines[y + 1], lines[y + 2]);
    assert_eq!((axis[col(60.0)], lets[col(60.0)]), ('●', letter("@12")), "past an hour: the end");
    assert_eq!(axis[usize::from(x0)], '┴', "now's tick");
    assert!(lines[y + 2].starts_with(&format!("  ? {}", letter("@11"))), "{}", lines[y + 2]);
    let Some(pics::Placed { x, y: py, w, pic: Pic::Axis { marks, .. }, .. }) = f.pics.iter().find(|p| matches!(p.pic, Pic::Axis { .. })) else { panic!("no axis picture") };
    assert_eq!((*x, usize::from(*py), *w), (x0, y + 1, n));
    let pms: Vec<u16> = marks.iter().map(|m| m.0).collect();
    assert_eq!(pms[0], 1000, "@12 at the end");
    assert!(pms[1].abs_diff(strip::per_mille(12.0)) <= 1000 / (4 * n) + 1, "@2 to a quarter cell: {pms:?}");
    assert_eq!(f.landing.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["@12", "@2"]);
    // Past its deadline: at now, in the warning colour.
    let mut rows = families();
    with_eta(&mut rows, "@2", NOW - 15);
    let f = lay(&v_of(rows), 197, 62);
    let y = y_of(&f, "LANDING");
    let buf = paint(&f);
    assert_eq!(buf[(x0, y as u16 + 1)].symbol(), "●", "{}", text(&f));
    assert_eq!(buf[(x0, y as u16 + 1)].fg, Ink::Pal("peach").color());
    // Nobody working: no strip.
    assert!(!text(&lay(&v_of(calm(3)), 197, 62)).contains("LANDING"));
}

/// One noisy report moves a landing a cell, not across the strip: the
/// frame starts from the last frame's landings.
#[test]
fn a_landing_is_smoothed_across_frames() {
    let v = timed();
    let o = ov::Opts { now: Some(NOW as f64), ..opts(None) };
    let a = ov::layout(&v, &Content::default(), 197, 62, &o);
    let was = a.landing.iter().find(|l| l.key == "@2").unwrap().clone();
    // The same @2, drawn a moment ago at the far left: one cell from there.
    let prev = vec![strip::Landing { key: "@2".into(), pm: 0, at: NOW as f64 - 5.0 }];
    let b = ov::layout(&v, &Content::default(), 197, 62, &ov::Opts { landing: prev, ..o.clone() });
    let now = b.landing.iter().find(|l| l.key == "@2").unwrap();
    let n = 193 - ov::GUTTER;
    assert_eq!(strip::cell(now.pm, n), 1, "one cell toward {}", was.pm);
    assert!(b.settling, "still walking: the next frame is due a step from now");
    // Where it was a moment ago (within a cell): exactly where its ETR says.
    let c = ov::layout(&v, &Content::default(), 197, 62, &ov::Opts { landing: a.landing.clone(), ..o.clone() });
    assert_eq!(c.landing, a.landing);
    assert!(!a.settling && !c.settling);
    // An ETR gone for a frame keeps its landing, so its return walks.
    let mut rows = families();
    with_eta(&mut rows, "@12", NOW + 5400);
    let d = ov::layout(&v_of(rows), &Content::default(), 197, 62, &ov::Opts { landing: a.landing.clone(), ..o });
    assert_eq!(d.landing.iter().find(|l| l.key == "@2"), a.landing.iter().find(|l| l.key == "@2"), "@2 has no ETR here: kept");
}

/// The picture layer: a rule down each drawn card's left cell (its whole
/// height), a bar over each progress row's glyphs, the headers'
/// underlines, the axis; [`ov::paint`] keeps the glyphs (the fallback),
/// [`ov::paint_pics`] blanks every cell under a picture to its ground.
#[test]
fn the_pictures_sit_on_their_glyphs() {
    let v = timed();
    let f = lay(&v, 197, 62);
    let glyphs = paint(&f);
    let mut with = Buffer::empty(Rect::new(0, 0, f.width, f.height));
    ov::paint_pics(&f, &mut with);
    for h in f.hits.iter().filter(|h| h.kind == HitKind::Card) {
        let r = f.pics.iter().find(|p| matches!(p.pic, Pic::Rule(_)) && p.x == h.x && p.y == h.y).unwrap_or_else(|| panic!("{}: no rule", h.key));
        assert!((r.w, r.h >= h.h) == (1, true), "{}: {r:?}", h.key);
    }
    let rule = |k: &str| f.pics.iter().find(|p| matches!(p.pic, Pic::Rule(_)) && p.x == hit_of(&f, k).x && p.y == hit_of(&f, k).y).map(|p| p.pic.clone());
    assert_eq!((rule("@2"), rule("@24"), rule("@25")), (Some(Pic::Rule(Ink::Pal("blue"))), Some(Pic::Rule(Ink::Pal("red"))), Some(Pic::Rule(Ink::Pal("green")))));
    let bars: Vec<&pics::Placed> = f.pics.iter().filter(|p| matches!(p.pic, Pic::Bar { .. })).collect();
    assert!(bars.len() >= 3, "{bars:?}");
    for p in f.pics.iter().filter(|p| !matches!(p.pic, Pic::Axis { .. })) {
        for y in p.y..p.y + p.h {
            for x in p.x..p.x + p.w {
                let g = glyphs[(x, y)].symbol();
                assert!([pics::RULE_GLYPH, pics::FILL_GLYPH, pics::ROOM_GLYPH].contains(&g), "({x},{y}) under {p:?}: {g:?}");
                assert_eq!((with[(x, y)].symbol(), with[(x, y)].bg), (" ", glyphs[(x, y)].bg), "blanked to its ground");
            }
        }
    }
    // @2's bar: done 80%, its pace somewhere before the end, over its glyphs.
    let h = hit_of(&f, "@2");
    let by = h.y + bar_at(&rows_of(&f, "@2")) as u16;
    let b = bars.iter().find(|p| p.y == by && p.x == h.x + 2).expect("@2's bar");
    let Pic::Bar { done, pace, .. } = &b.pic else { unreachable!() };
    assert_eq!(*done, Some(800));
    assert!(pace.is_some_and(|p| p > 0 && p < 1000), "{pace:?}");
    assert_eq!(usize::from(b.w), usize::from(h.w) - 3 - crate::overview::card::STAT_W);
    // Every placement inside the screen.
    for (w, h) in SIZES {
        let f = lay(&v, w, h);
        for p in &f.pics {
            assert!(p.x + p.w <= w && p.y + p.h <= h && p.w > 0 && p.h > 0, "{w}x{h}: {p:?}");
        }
    }
}

/// Nothing: says so. Only idle: their line and no lanes. Only working: one
/// lane, the whole width, three cards a row. Only needing him: the same for
/// NEEDS YOU, and no strip.
#[test]
fn empty_and_one_lane() {
    let f = lay(&v_of(vec![row("main", 0, "@1", &[("home", "1"), ("space_index", "1")])]), 120, 30);
    assert!(text(&f).contains("no agents running"), "{}", text(&f));
    assert!(f.sel.is_none() && f.order.is_empty() && f.hits.is_empty() && f.lanes.is_empty());
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let mut nav = nav_on(&f);
    for k in [Key::Enter, Key::Down, Key::Tab, Key::Char(RIGHT)] {
        assert!(!nav.act(k, &shown, now, &mut fx));
    }
    assert!(fx.went.is_empty());
    // Only idle: their cards take the grid, nothing selected yet.
    let v = v_of(calm(4));
    let f = lay(&v, 120, 30);
    let t = text(&f);
    assert!(!t.contains("nobody is working") && t.contains("○ IDLE  4") && !t.contains("WORKING"), "{t}");
    assert!(f.hits.iter().all(|h| h.kind == HitKind::Card) && f.hits.len() == 4 && f.sel.is_none(), "{t}");
    check_accounting("calm", &v, &f);
    // Thirty idle in a small panel: the oldest fold into chips.
    let v = v_of(calm(30));
    let f = lay(&v, 120, 30);
    assert!(f.hits.iter().any(|h| h.kind == HitKind::Chip) && f.order.len() < 30 && blank_run(&f) <= 2, "{}", text(&f));
    check_accounting("calm30", &v, &f);
    let v = v_of(tabs(4, 1));
    let f = lay(&v, 197, 62);
    assert_eq!(f.lanes.iter().map(|l| l.band).collect::<Vec<_>>(), [ov::Band::Main, ov::Band::Low]);
    assert_eq!((lane_of(&f, ov::Band::Main).w, lane_of(&f, ov::Band::Main).cols), (193, 2));
    assert!(!text(&f).contains("NEXT MOVE"));
    let asks: Vec<String> = families().into_iter().map(|r| r.replace("running", "idle")).collect();
    let f = lay(&v_of(asks), 197, 62);
    assert_eq!(f.lanes.iter().map(|l| (l.band, l.w)).collect::<Vec<_>>(), [(ov::Band::Main, 193), (ov::Band::Low, 193)]);
    assert!(!text(&f).contains("LANDING") && text(&f).contains("NEXT MOVE"));
}

/// Narrow: one card column (two from 70 cells); everything still drawn
/// and reachable at 80x20. Short: a two-row strip, then none, then no
/// banner.
#[test]
fn narrow_and_short() {
    let v = timed();
    for w in [60u16, 80, 100, 109] {
        let f = lay(&v, w, 40);
        let mn = lane_of(&f, ov::Band::Main).clone();
        assert!(mn.cols <= 2 && (w >= 74 || mn.cols == 1), "{w}: {:?}", f.lanes);
        check_bounds("narrow", &f);
        check_accounting("narrow", &v, &f);
        assert!(rows_of(&f, "@24")[0].contains("failed"));
    }
    let (dv, dc) = day(4, 4);
    let f = lay_c(&dv, &dc, 80, 20);
    assert_eq!(f.order.len(), 8, "{}", text(&f));
    assert!(blank_run(&f) <= 2 && text(&f).contains("LANDING"), "{}", text(&f));
    check_bounds("80x20", &f);
    let f = lay(&v, 80, 40);
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    assert_eq!(nav.sel.as_deref(), Some("@24"));
    let mut fx = Fx::default();
    // ↓ walks down the main band and on into the low band.
    for _ in 0..8 {
        nav.act(Key::Down, &shown, now, &mut fx);
    }
    let s = nav.sel.clone().unwrap();
    assert_eq!(f.slot(&s).map(|s| f.lanes[s.lane].band), Some(ov::Band::Low), "{s}\n{}", text(&f));
    // Short: the NEEDS YOU card stays whole.
    for h in [15u16, 16, 18, 20] {
        let f = ov::layout(&v, &Content::default(), 80, h, &opts(Some("@3")));
        assert!(hit_of(&f, "@3").h >= 2, "{h}:\n{}", text(&f));
        check_accounting("short", &v, &f);
    }
    let t = |h: u16| text(&lay(&v, 120, h));
    assert!(t(30).lines().nth(3).is_some_and(|l| l.contains("┴")), "three rows: the labels, then the axis:\n{}", t(30));
    assert!(t(29).lines().nth(1).is_some_and(|l| l.contains("LANDING") && l.contains("┴")), "two rows: the axis first:\n{}", t(29));
    assert!(t(18).contains("LANDING") && !t(17).contains("LANDING") && t(17).contains("NEXT MOVE"));
    assert!(t(14).contains("NEXT MOVE") && !t(13).contains("NEXT MOVE"));
    assert!(t(13).contains("WORKING"));
}

/// ← → ↑ ↓ follow the grid as drawn (↑ ↓ to the card above or below its
/// middle, on into the low band); ⇥ ⇧⇥ walk every card and wrap.
#[test]
fn the_arrows_and_tab() {
    let f = lay(&v_of(families()), 197, 62);
    // (Three by two: @24 @3 @23 / @12 @2 @11; the low band: @25 @14 @22 @5
    // in its first row.)
    assert_eq!(card_rows(&f, ov::Band::Main).iter().map(|r| r.1.len()).collect::<Vec<_>>(), [3, 3], "{}", text(&f));
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let mut nav = nav_on(&f);
    assert_eq!(nav.sel.as_deref(), Some("@24"));
    let mut go = |k: Key, want: &str| {
        assert!(!nav.act(k, &shown, now, &mut fx));
        assert_eq!(nav.sel.as_deref(), Some(want), "{k:?}");
    };
    go(Key::Char(LEFT), "@24");
    go(Key::Up, "@24");
    go(Key::Char(RIGHT), "@3");
    go(Key::Char(RIGHT), "@23");
    go(Key::Char(RIGHT), "@23");
    go(Key::Down, "@11");
    go(Key::Char(LEFT), "@2");
    go(Key::Up, "@3");
    go(Key::Down, "@2");
    go(Key::Char(LEFT), "@12");
    go(Key::Down, "@25");
    go(Key::Up, "@12");
    go(Key::Down, "@25");
    go(Key::Char(RIGHT), "@14");
    go(Key::Char(LEFT), "@25");
    go(Key::Up, "@12");
    go(Key::Tab, "@2");
    go(Key::BackTab, "@12");
    go(Key::BackTab, "@23");
    assert!(fx.went.is_empty(), "moving goes nowhere");
    // ⇥ visits every card once, in order, and wraps.
    let mut seen = Vec::new();
    let mut nav = nav_on(&f);
    for _ in 0..f.order.len() {
        seen.push(nav.sel.clone().unwrap());
        nav.act(Key::Tab, &shown, now, &mut Fx::default());
    }
    assert_eq!(seen, f.order);
    assert_eq!(nav.sel.as_deref(), Some("@24"));
}

/// ↑ ↓ line up by what is drawn: from a wide card of a short row, the card
/// under its middle; every card is reached by the arrows alone.
#[test]
fn the_arrows_reach_every_card() {
    for (w, i, size) in [(3usize, 0usize, (150u16, 30u16)), (5, 4, (150, 30)), (4, 4, (120, 22)), (6, 6, (200, 50)), (1, 9, (150, 30))] {
        let (v, c) = day(w, i);
        let f = lay_c(&v, &c, size.0, size.1);
        let (shown, now) = on_screen(&f);
        let mut seen: std::collections::BTreeSet<String> = Default::default();
        let mut nav = nav_on(&f);
        nav.sel = f.order.first().cloned();
        // Row by row: → to the row's end, ← back, ↓.
        for _ in 0..f.order.len() {
            for k in [Key::Char(RIGHT); 8].into_iter().chain([Key::Char(LEFT); 8]) {
                seen.insert(nav.sel.clone().unwrap());
                nav.act(k, &shown, now, &mut Fx::default());
            }
            nav.act(Key::Down, &shown, now, &mut Fx::default());
        }
        assert_eq!(seen.len(), f.order.len(), "{w}w+{i}i: {seen:?}\n{}", text(&f));
    }
    // Three: two above, one wide card under them; ↓ from either lands on it,
    // ↑ from it on the one above its middle (the first, at a tie).
    let (v, c) = day(3, 0);
    let f = lay_c(&v, &c, 150, 30);
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    for from in ["@300", "@301"] {
        nav.sel = Some(from.into());
        nav.act(Key::Down, &shown, now, &mut Fx::default());
        assert_eq!(nav.sel.as_deref(), Some("@302"));
    }
    nav.act(Key::Up, &shown, now, &mut Fx::default());
    assert_eq!(nav.sel.as_deref(), Some("@300"));
}

/// More cards than fit: the main band scrolls by whole rows to keep the
/// selection in view, says on its label row what is out of view, and
/// moves only as far as the selection needs.
#[test]
fn a_band_scrolls_with_the_selection() {
    let v = v_of(tabs(30, 2));
    let (w, h) = (100, 24);
    let mut f = lay(&v, w, h);
    assert_eq!(f.order.len(), 30);
    assert!(text(&f).contains("↓") && text(&f).contains("more"), "{}", text(&f));
    assert_eq!(f.offs, [0, 0]);
    let mut fx = Fx::default();
    for i in 1..30 {
        let (shown, now) = on_screen(&f);
        let mut nav = nav_on(&f);
        assert!(!nav.act(Key::Tab, &shown, now, &mut fx));
        f = ov::layout(&v, &Content::default(), w, h, &ov::Opts { offs: f.offs, ..opts(nav.sel.as_deref()) });
        let sel = f.sel.clone().unwrap();
        assert_eq!(sel, f.order[i], "{i}");
        let hh = hit(&f, &sel).unwrap_or_else(|| panic!("{i}: {sel} off screen:\n{}", text(&f)));
        assert!(hh.h >= 3, "{i}: whole: {hh:?}");
        check_bounds("scroll", &f);
        check_accounting("scroll", &v, &f);
        assert!(blank_run(&f) <= 2, "{}", text(&f));
    }
    assert!(f.offs[0] > 0 && text(&f).contains("↑"), "{}", text(&f));
    // ↓ from the top: a row down, scrolled in as needed.
    let top = lay(&v, w, h);
    let (shown, now) = on_screen(&top);
    let mut nav = nav_on(&top);
    nav.sel = top.order.first().cloned();
    let cols = usize::from(lane_of(&top, ov::Band::Main).cols);
    nav.act(Key::Down, &shown, now, &mut Fx::default());
    assert_eq!(nav.sel.as_ref(), top.order.get(cols));
    // ↑ moves the selection up the window, not the window.
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    let was = hit_of(&f, f.sel.as_deref().unwrap()).y;
    nav.act(Key::Up, &shown, now, &mut Fx::default());
    let g = ov::layout(&v, &Content::default(), w, h, &ov::Opts { offs: f.offs, ..opts(nav.sel.as_deref()) });
    assert_eq!(g.offs, f.offs);
    assert!(hit_of(&g, nav.sel.as_deref().unwrap()).y < was);
    let (shown, now) = on_screen(&g);
    let mut fx = Fx::default();
    assert!(nav_on(&g).act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: g.sel.clone().unwrap(), session: "main".into() }]);
}

/// The scroll and grid arithmetic itself.
#[test]
fn the_scroll_and_the_shapes() {
    // 10 rows, 4 seen: moves only as far as the selection needs.
    assert_eq!(ov::scroll(10, 4, 0, None), 0);
    assert_eq!(ov::scroll(10, 4, 0, Some(3)), 0);
    assert_eq!(ov::scroll(10, 4, 0, Some(5)), 2);
    assert_eq!(ov::scroll(10, 4, 2, Some(3)), 2);
    assert_eq!(ov::scroll(10, 4, 5, Some(1)), 1);
    assert_eq!(ov::scroll(10, 4, 9, None), 6, "no blank tail");
    assert_eq!(ov::scroll(3, 4, 2, Some(2)), 0);
    // Even rows, the first the fuller; cells shared, the first the wider.
    assert_eq!((ov::split(5, 2), ov::split(6, 2), ov::split(3, 2)), (vec![3, 2], vec![3, 3], vec![2, 1]));
    assert_eq!(ov::spans(3, 100), [(0, 32), (34, 32), (68, 32)]);
    assert_eq!(ov::spans(2, 101), [(0, 50), (52, 49)]);
    // The shape: by the aspect, a column narrower than the least never.
    let s = |n, w, h| ov::shape(n, w, h, ov::CARD_MIN, (4, u16::MAX));
    assert_eq!((s(1, 146, 21), s(2, 146, 21), s(4, 146, 21), s(6, 146, 21)), (Some(1), Some(1), Some(2), Some(2)));
    assert_eq!(s(6, 86, 50), Some(3), "tall and narrow: two by three");
    assert_eq!(s(6, 146, 8), None, "too short for full cards");
    assert_eq!(ov::shape(2, 20, 30, ov::CARD_MIN, (4, u16::MAX)), Some(2), "one column always may");
}

/// The default: the first needs-you card, else his own tab's, else the
/// first working card; a selection holds while its card is there.
#[test]
fn the_default_selection() {
    let pick = |rows: Vec<String>, here: Option<&str>| {
        let f = ov::layout(&v_of(rows), &Content::default(), 132, 40, &ov::Opts { here: here.map(str::to_string), ..ov::Opts::default() });
        nav_on(&f).sel
    };
    assert_eq!(pick(families(), Some("@2")).as_deref(), Some("@24"));
    let calm_fam: Vec<String> = families().into_iter().map(|r| r.replace("needs-input", "idle").replace("failed", "idle")).collect();
    assert_eq!(pick(calm_fam.clone(), Some("@2")).as_deref(), Some("@2"), "his own tab");
    assert_eq!(pick(calm_fam.clone(), Some("@14")).as_deref(), Some("@12"), "his own idle tab: the first working");
    assert_eq!(pick(calm_fam, Some("@nowhere")).as_deref(), Some("@12"));
    let v = v_of(families());
    let f = ov::layout(&v, &Content::default(), 132, 40, &opts(Some("@3")));
    assert_eq!(f.sel.as_deref(), Some("@3"));
    let f = ov::layout(&v, &Content::default(), 132, 40, &opts(Some("@25")));
    assert_eq!(f.sel.as_deref(), Some("@25"), "a done card holds the selection");
    // Folded into a chip: no card, the default.
    let (dv, dc) = day(10, 2);
    let f = ov::layout(&dv, &dc, 120, 22, &opts(Some("@401")));
    assert_eq!(f.sel.as_deref(), Some("@300"), "{}", text(&f));
}

#[test]
fn letters_select_and_go() {
    let v = v_of(families());
    let f = lay(&v, 132, 40);
    let (shown, now) = on_screen(&f);
    let Letter::Single(c) = letter_of(&v, "@12") else { panic!("@12 has a single letter") };
    let mut nav = Nav::default();
    let mut fx = Fx::default();
    assert!(!nav.act(Key::Char(c), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@12"));
    assert!(nav.act(Key::Enter, &shown, now, &mut fx), "⏎ closes");
    assert_eq!(fx.went, [Target::Go { win: "@12".into(), session: "tmux".into() }]);
    // A done agent has a card too: its letter selects it.
    let Letter::Single(d) = letter_of(&v, "@25") else { panic!("@25 has a single letter") };
    let mut nav = Nav::default();
    assert!(!nav.act(Key::Char(d), &shown, now, &mut Fx::default()));
    assert_eq!(nav.sel.as_deref(), Some("@25"));
    // A folded agent's letter (a chip): straight there.
    let (dv, dc) = day(10, 2);
    let g = lay_c(&dv, &dc, 120, 22);
    let (gs, gn) = on_screen(&g);
    let chip = g.hits.iter().find(|h| h.kind == HitKind::Chip).expect("a chip").key.clone();
    let Letter::Single(l) = letter_of(&dv, &chip) else { panic!("{chip} has a single letter") };
    let mut fx = Fx::default();
    assert!(Nav::default().act(Key::Char(l), &gs, gn, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: chip, session: "main".into() }]);
    // ⌥W + letter: straight there.
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(Key::AltW, &shown, now, &mut fx));
    assert!(nav.act(Key::Char(c), &shown, now, &mut fx));
    assert_eq!(fx.went.len(), 1);
    if let Some(c) = ('a'..='z').find(|c| !f.letters.iter().any(|(l, _)| *l == Letter::Single(*c))) {
        let mut fx = Fx::default();
        let mut nav = Nav::default();
        assert!(!nav.act(Key::Char(c), &shown, now, &mut fx));
        assert!(nav.msg.is_some() && fx.went.is_empty());
    }
}

/// A click on a card, a kid's row, a chip or the banner goes there; a
/// release, the wheel, the header, the strip do nothing.
#[test]
fn clicks() {
    let v = timed();
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    for (k, kind) in [("@2", HitKind::Card), ("@3", HitKind::Card), ("@16", HitKind::Kid), ("@14", HitKind::Card), ("@25", HitKind::Card)] {
        let h = f.hits.iter().find(|h| h.key == k && h.kind == kind).unwrap_or_else(|| panic!("{k} {kind:?}")).clone();
        let mut fx = Fx::default();
        assert!(Nav::default().act(click(h.x + h.w - 1, h.y + h.h - 1), &shown, now, &mut fx), "{k}");
        let Target::Go { win, .. } = &fx.went[0] else { panic!("{:?}", fx.went) };
        assert_eq!(win, k);
    }
    let b = f.hits.iter().find(|h| h.kind == HitKind::Banner).expect("the banner's hit").clone();
    assert_eq!(b.key, "@24");
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(nav.act(click(b.x + 5, b.y + 1), &shown, now, &mut fx));
    assert_eq!((fx.went.len(), nav.sel.as_deref()), (1, Some("@24")));
    let h = hit_of(&f, "@2").clone();
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(Key::Mouse(Mouse { button: 0, col: h.x, row: h.y, press: false }), &shown, now, &mut fx));
    assert!(!nav.act(Key::Mouse(Mouse { button: 64, col: h.x, row: h.y, press: true }), &shown, now, &mut fx));
    assert!(!nav.act(click(10, 0), &shown, now, &mut fx));
    assert!(!nav.act(click(40, y_of(&f, "LANDING") as u16 + 1), &shown, now, &mut fx));
    assert!(fx.went.is_empty());
}

/// The header's pills count each state (and parked), dropped from the right
/// when narrow; the footer's keys keep esc longest.
#[test]
fn the_edges() {
    let f = lay(&v_of(families()), 197, 62);
    let top = text(&f).lines().next().unwrap().to_string();
    assert!(top.starts_with("  OVERVIEW") && top.contains("◉ 3 need you   ◐ 3 working   ✓ 1 done   ○ 6 idle"), "{top}");
    let buf = paint(&f);
    let x = top[..top.find("◉ 3").unwrap()].chars().count() as u16;
    assert_eq!((buf[(x, 0)].fg, buf[(x, 0)].bg), (Ink::Pal("yellow").color(), Ink::Mix("yellow", 16).color()));
    let foot = ov::plain(&buf)[usize::from(f.height - 1)].clone();
    assert!(foot.contains("a-z go") && foot.contains("←→↑↓ ⇥ move") && foot.contains("⏎ open") && foot.contains("esc close"), "{foot}");
    for (name, v) in fixtures() {
        for w in [30u16, 44, 60, 120, 197] {
            let f = lay(&v, w, 30);
            let lines = ov::plain(&paint(&f));
            assert!(lines[0].contains("OVERVIEW"), "{name} {w}: {}", lines[0]);
            assert!(lines[usize::from(f.height - 1)].contains("esc close"), "{name} {w}: {}", lines[usize::from(f.height - 1)]);
        }
    }
    let t = text(&lay(&v_of(families()), 60, 30));
    assert!(t.lines().next().unwrap().contains("◉ 3 need you") && !t.lines().next().unwrap().contains("idle"), "{t}");
}

/// No pane: nothing from any terminal, no shell (its letter still goes
/// there), parked only counted.
#[test]
fn no_pane_and_no_shells() {
    let v = v_of(three());
    let f = lay(&v, 197, 62);
    let t = text(&f);
    assert!(!t.contains("/x/notes") && !t.contains("SHELLS") && !t.contains("SPACES") && !t.contains("live"), "{t}");
    assert!(f.hits.iter().all(|h| h.key != "@6"));
    assert!(t.contains("▪ 1 parked"), "{t}");
    assert!(hit(&f, "@901").is_none(), "parked: a count");
    let (l, tg) = f.letters.iter().find(|(_, t)| matches!(t, Target::Shell { win, .. } if win == "@6")).cloned().expect("the shell's letter");
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let Letter::Single(c) = l else { return };
    assert!(Nav::default().act(Key::Char(c), &shown, now, &mut fx));
    assert_eq!(fx.went, [tg]);
}

#[test]
fn every_agent_is_reachable_once_at_every_size() {
    for (name, v) in fixtures() {
        for (w, h) in SIZES.into_iter().chain([(101, 31), (250, 70), (300, 30), (99, 40), (120, 19), (60, 30), (40, 12), (29, 10)]) {
            let f = lay_c(&v, &texts(), w, h);
            check_bounds(&name, &f);
            check_accounting(&name, &v, &f);
        }
    }
}

/// A long line wraps to the lines its card has room for (what it is doing
/// to three at most, a question to six), the last cut with `…`; never past
/// the card.
#[test]
fn a_long_line_wraps_then_is_cut() {
    let mut rows = families();
    let long = "This label is far too long for any card on the deck to show in full so it goes on and on past the edge of even the widest card on the widest screen anybody owns, without ever wrapping onto another row";
    let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some("@2")).unwrap();
    rows[i] = rows[i].replace("running tests", long);
    let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some("@3")).unwrap();
    rows[i] = rows[i].replace("Which deck?", long);
    let v = v_of(rows);
    for (w, h) in SIZES.into_iter().filter(|s| s.1 >= 30) {
        let f = ov::layout(&v, &Content::default(), w, h, &opts(Some("@2")));
        let r = rows_of(&f, "@2");
        let words: Vec<&String> = r[if bar_at(&r) <= 2 { 1 } else { 2 }..bar_at(&r)].iter().filter(|l| !l.trim().trim_start_matches('▎').trim().is_empty()).collect();
        assert!((1..=3).contains(&words.len()) && (words.last().unwrap().contains('…') || words.last().unwrap().contains("another row")), "{w}x{h}: {r:?}");
        check_bounds("long", &f);
        let f = ov::layout(&v, &Content::default(), w, h, &opts(Some("@3")));
        let q = rows_of(&f, "@3");
        // (Full form: the label on a row of its own; compact: beside the
        // question's first line.)
        let k = q.iter().position(|l| l.contains("ASKS YOU")).unwrap_or_else(|| panic!("{w}x{h}: {q:?}"));
        let told: Vec<String> = q[k..].iter().map(|l| l.replace("ASKS YOU", "").trim().trim_start_matches('▎').trim().to_string()).filter(|l| !l.is_empty()).collect();
        assert!((1..=6).contains(&told.len()), "{w}x{h}: {q:?}");
        let all = told.join(" ");
        assert!(all.ends_with('…') || all.ends_with("another row"), "{w}x{h}: {q:?}");
    }
}

/// The title an agent has (cards, kids, needs and all).
fn title_of(v: &ViewModel, win: &str) -> String {
    v.agents().chain(&v.pinned).chain(&v.desk).chain(v.needs.iter().map(|n| &n.agent)).find(|a| a.window_id == win).map(|a| a.title.clone()).unwrap_or_default()
}

/// Whether `key`'s card is in its full form: the title on a row of its own
/// under the meta line (compact: on the meta line).
fn full_form(f: &OFrame, v: &ViewModel, key: &str) -> Option<bool> {
    let t: String = title_of(v, key).chars().take(10).collect();
    if t.is_empty() {
        return None;
    }
    let r = rows_of(f, key);
    Some(r.len() >= 2 && r[1].trim_start_matches('▎').trim_start().starts_with(&t))
}

/// Every card of a band has the same form, also when the band's rows come
/// out of different heights (the spare rows only add lines).
#[test]
fn a_band_has_one_form() {
    let mut uneven = 0;
    let mut cases: Vec<(String, ViewModel, Content, (u16, u16))> = Vec::new();
    for (wk, i) in [(1, 9), (10, 2), (4, 4), (6, 6), (0, 6), (4, 0), (6, 0), (2, 0), (1, 0)] {
        for s in [(150, 30), (120, 22), (200, 50)] {
            let (v, c) = day(wk, i);
            cases.push((format!("day({wk}, {i})"), v, c, s));
        }
    }
    for s in [(197, 62), (60, 24), (132, 40), (80, 30)] {
        cases.push(("crowd(8, 9)".into(), v_of(crowd(8, 9)), texts(), s));
        cases.push(("families".into(), timed(), texts(), s));
    }
    for (name, v, c, (w, h)) in &cases {
        let f = lay_c(v, c, *w, *h);
        for li in 0..f.lanes.len() {
            let keys: Vec<&str> = f.grid.iter().filter(|s| s.lane == li).map(|s| s.key.as_str()).filter(|k| f.hits.iter().any(|h| h.key == *k && h.kind == HitKind::Card)).collect();
            let forms: Vec<(&str, bool)> = keys.iter().filter_map(|k| full_form(&f, v, k).map(|b| (*k, b))).collect();
            assert!(forms.windows(2).all(|p| p[0].1 == p[1].1), "{name} {w}x{h} lane {li}: {forms:?}\n{}", text(&f));
            let mut ys: Vec<(u16, u16)> = keys.iter().map(|k| hit_of(&f, k)).filter(|h| !f.hits.iter().any(|k| k.kind == HitKind::Kid && k.x == h.x && k.y >= h.y && k.y <= h.y + 12)).map(|h| (h.y, h.h)).collect();
            ys.dedup();
            if ys.iter().any(|r| r.1 != ys[0].1) {
                uneven += 1;
            }
        }
    }
    assert!(uneven > 0, "no case had rows of different heights: the test proves nothing");
}

/// A word wider than its line (a URL, a path, CJK with no spaces) breaks at
/// the line's edge, never inside a grapheme, and a card grows lines for it.
#[test]
fn a_word_wider_than_the_line_breaks() {
    use crate::overview::card::wrap;
    use crate::text::wez::dwidth;
    let url = format!("https://example.com/{}", "a1b2c3d4e5".repeat(18));
    assert_eq!(url.len(), 200);
    let ls = wrap(&url, 40, 10);
    assert_eq!(ls.len(), 5, "{ls:?}");
    assert_eq!(ls.concat(), url);
    let ls = wrap(&url, 40, 3);
    assert!(ls.len() == 3 && ls.iter().all(|l| dwidth(l) <= 40) && ls[2].ends_with(" …"), "{ls:?}");
    // It starts on the line before when that has room for a few cells.
    let ls = wrap(&format!("see {url}"), 40, 10);
    assert!(ls[0].starts_with("see https://") && dwidth(&ls[0]) == 40, "{ls:?}");
    let cjk = "我们已经把论文交上去了，引用也都检查过了。两个来源换成了更新的版本，其余的保持不变。";
    let ls = wrap(cjk, 30, 10);
    assert!(ls.len() >= 3 && ls.iter().all(|l| dwidth(l) <= 30), "{ls:?}");
    assert_eq!(ls.concat(), cjk);
    // A combining mark stays with its letter.
    let e = "e\u{301}".repeat(30);
    let ls = wrap(&e, 7, 10);
    assert!(ls.iter().all(|l| !l.starts_with('\u{301}') && dwidth(l) <= 7), "{ls:?}");
    assert_eq!(ls.concat(), e);
    // On a card: what it is doing, and a question.
    let mut rows = families();
    let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some("@2")).unwrap();
    rows[i] = rows[i].replace("running tests", &url);
    let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some("@3")).unwrap();
    rows[i] = rows[i].replace("Which deck?", cjk);
    let v = v_of(rows);
    let f = ov::layout(&v, &Content::default(), 197, 62, &opts(Some("@2")));
    let r = rows_of(&f, "@2");
    let words = r[2..bar_at(&r)].iter().filter(|l| l.contains("a1b2")).count();
    assert!(words >= 2, "{r:?}\n{}", text(&f));
    let q = rows_of(&f, "@3");
    let told = q.iter().filter(|l| l.contains('的') || l.contains('了')).count();
    assert!(told >= 2, "{q:?}\n{}", text(&f));
    check_bounds("wide words", &f);
}

/// Input resolves against the frame ON SCREEN, and a card that only just
/// moved under the pointer takes no press.
#[test]
fn input_goes_by_the_frame_on_screen_and_a_moved_card_waits() {
    let here = ("@4", "main");
    let a = lay(&built_of(families(), here, "all", "spaces"), 132, 40);
    // The same day without @12: @2 moves up into its place.
    let gone = |r: &String| r.split('\x1f').any(|f| f == "@12");
    let b = lay(&built_of(families().into_iter().filter(|r| !gone(r)).collect(), here, "all", "spaces"), 132, 40);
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
    let a = lay(&built_of(families(), here, "all", "spaces"), 132, 40);
    let mut nav = nav_on(&a);
    let drawn = nav.sel.clone().unwrap();
    let (shown, now) = on_screen(&a);
    let mut fx = Fx::default();
    assert!(nav.handle(&[Key::Enter], &shown, now, &mut fx));
    assert!(matches!(&fx.went[..], [Target::Go { win, .. }] if *win == drawn), "{:?}", fx.went);
}

#[test]
fn the_ways_out_and_space_does_nothing() {
    let f = lay(&v_of(families()), 132, 40);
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
    let f = lay(&v, 132, 40);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx { fail: Some("pane gone".into()), ..Fx::default() };
    let mut nav = nav_on(&f);
    assert!(!nav.act(Key::Enter, &shown, now, &mut fx), "a failed go stays open");
    assert_eq!(nav.msg.as_deref(), Some("pane gone"));
    let g = ov::layout(&v, &Content::default(), 132, 40, &ov::Opts { msg: nav.msg.clone(), ..ov::Opts::default() });
    assert!(ov::plain(&paint(&g))[0].contains("✕ pane gone"), "{}", ov::plain(&paint(&g))[0]);
    assert!(!nav.act(Key::Down, &shown, now, &mut fx));
    assert_eq!(nav.msg, None, "the next key clears it");
}

/// A paste (a burst of printable keys) selects nothing and goes nowhere;
/// typing one letter still selects.
#[test]
fn a_paste_is_swallowed() {
    let v = v_of(families());
    let f = lay(&v, 132, 40);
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

#[test]
fn nothing_panics_at_any_size() {
    let vs = [v_of(crowd(8, 9)), v_of(brood(6)), built_of(families(), ("@2", "main"), "all", "inbox"), v_of(vec![row("main", 0, "@1", &[("home", "1")])])];
    for v in &vs {
        for (w, h) in [(1, 1), (0, 0), (2, 1), (500, 200), (41, 3), (99, 29), (100, 20), (100, 19), (89, 12), (40, 12), (43, 200), (100, 13), (30, 8), (29, 8), (30, 7)] {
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

/// Hits never overlap and no key repeats.
#[test]
fn hits_do_not_overlap_or_repeat() {
    let mut bad = Vec::new();
    for (name, v) in fixtures() {
        for (w, h) in SIZES.into_iter().chain([(300, 22), (100, 200), (143, 40), (99, 30), (40, 20)]) {
            let f = lay_c(&v, &texts(), w, h);
            for (i, a) in f.hits.iter().enumerate() {
                for b in &f.hits[i + 1..] {
                    if a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h {
                        bad.push(format!("{name} {w}x{h}: overlap {} {}", a.key, b.key));
                    }
                }
            }
            // (The banner shares its card's key and target.)
            let mut keys: Vec<&String> = f.hits.iter().filter(|h| h.kind != HitKind::Banner).map(|h| &h.key).collect();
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
    for k in ["@11", "@25", "@16"] {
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
/// (no insight), the layout, the paint.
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

/// The insight's text reaches the cards through the feed: @11 (no report
/// label) says its transcript's last step.
#[test]
fn the_insight_text_reaches_the_cards() {
    let mut v = v_of(families());
    for a in v.spaces.iter_mut().flat_map(|s| s.agents.iter_mut()) {
        if a.window_id == "@11" {
            a.insight = Some(crate::insight::Insight { final_text: Some("Shipped the **fix**. Details follow.".into()), last_step: Some("Editing x.rs".into()), ..Default::default() });
        }
    }
    let tmux = crate::tmux::Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-ov-text-{}", std::process::id()))));
    let mut feed = crate::overview::feed::Feed::bare(tmux, Some(CLIENT.into()), crate::insight::Insights::off());
    let mut c = Content::default();
    feed.content(&v, &mut c);
    assert_eq!(c.texts["@11"].last_step.as_deref(), Some("Editing x.rs"));
    let f = lay_c(&v, &c, 132, 40);
    let r = rows_of(&f, "@11");
    assert!(r[2].contains("Editing x.rs"), "{r:?}");
}

/// A KEPT tab changes nothing: the same sections, cards and order (and
/// the same painted frame) with `@agent_kept` on some agents as without.
#[test]
fn kept_tabs_change_nothing() {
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
    for (w, h) in SIZES {
        let (fa, fb) = (lay(&a, w, h), lay(&b, w, h));
        assert_eq!(fa.order, fb.order);
        assert_eq!(text(&fa), text(&fb), "{w}x{h}");
    }
}

/// The frames, for a person to look at (writes the review file):
/// `OVERVIEW_FRAMES=<file> cargo test overview_frames_for_review --
/// --ignored`.
#[test]
#[ignore]
fn overview_frames_for_review() {
    let out = std::env::var("OVERVIEW_FRAMES").expect("OVERVIEW_FRAMES=<file>");
    let mut s = String::new();
    let mut sets: Vec<(String, ViewModel, Content, Vec<(u16, u16)>)> = Vec::new();
    for (w, i) in [(4, 0), (6, 0), (4, 4), (6, 6), (10, 2), (1, 9), (0, 6)] {
        let (v, c) = day(w, i);
        sets.push((format!("day: {w} working + {i} idle"), v, c, vec![(150, 30), (120, 22), (200, 50)]));
    }
    let big = vec![(197, 62), (132, 40), (80, 30), (60, 24)];
    for (name, v) in [("families (ETRs)", timed()), ("asking kid", v_of(asking_kid())), ("brood(6)", v_of(brood(6))), ("crowd: 8 more spaces of 9", v_of(crowd(8, 9))), ("calm(12)", v_of(calm(12)))] {
        sets.push((name.to_string(), v, texts(), big.clone()));
    }
    for (name, v, c, sizes) in &sets {
        for &(w, h) in sizes {
            let f = lay_c(v, c, w, h);
            s.push_str(&format!("==== {name} · {w}x{h} · selected {:?}\n", f.sel));
            for l in ov::plain(&paint(&f)) {
                s.push_str(l.trim_end());
                s.push('\n');
            }
            s.push('\n');
        }
    }
    std::fs::write(&out, s).expect("write the frames");
}

/// The families with projects: @2 `agent-ui/`, @3 `tmux/`, @25 `essays/`
/// (@11 none).
fn projected() -> ViewModel {
    let rows = families()
        .into_iter()
        .map(|r| r.replace("Agent collaboration", "agent-ui/Agent collaboration").replace("Kua Yu focus timing", "tmux/Kua Yu focus timing").replace("Finished essay", "essays/Finished essay"))
        .collect();
    v_of(rows)
}

/// A card's PROJECT is never in its title: it leads the line under the
/// title (`agent-ui · running tests`), at every size the Deck is opened
/// at; an asking card's inset label carries it at its right end; a card
/// with no project reads as before; the NEXT MOVE banner says it on its
/// second row, beside the space.
#[test]
fn the_project_leads_the_line_under_the_title() {
    let v = projected();
    for (w, h) in SIZES {
        let f = lay_c(&v, &texts(), w, h);
        for (id, title, proj) in [("@2", "Agent collaboration", "agent-ui"), ("@25", "Finished essay", "essays")] {
            if hit(&f, id).is_none() {
                continue;
            }
            let r = rows_of(&f, id);
            let Some(i) = r.iter().position(|l| l.contains(title)) else { continue };
            assert!(!r.iter().any(|l| l.contains(&format!("{proj}/"))), "{w}x{h} {id}: {r:#?}");
            if let Some(next) = r.get(i + 1).filter(|l| !l.contains('▰') && !l.contains('▱') && !l.trim_start_matches(['▎', ' ']).is_empty()) {
                assert!(next.contains(&format!("{proj} · ")), "{w}x{h} {id}: {r:#?}");
            }
        }
        assert!(!text(&f).contains("tmux/Kua") && !text(&f).contains("agent-ui/Agent"), "{w}x{h}:\n{}", text(&f));
    }
    let f = lay_c(&v, &texts(), 132, 40);
    let r = rows_of(&f, "@2");
    assert!(r[1].contains("Agent collaboration") && r[2].contains("agent-ui · running tests"), "{r:#?}");
    // No project: as before.
    let m = rows_of(&f, "@11");
    assert!(m[2].contains("Running cargo test") && !m[2].contains(" · "), "{m:?}");
    // An asking card's inset label: its project at the right end.
    let q = rows_of(&f, "@3");
    assert!(!q.iter().any(|l| l.contains("tmux/")), "{q:#?}");
    if let Some(l) = q.iter().find(|l| l.contains("ASKS YOU") && !l.contains("Which deck")) {
        assert!(l.trim_end().ends_with("tmux"), "{q:#?}");
    }
    // The banner: the title alone, the project on its second row.
    let all = text(&f);
    let lines: Vec<&str> = all.lines().collect();
    if let Some(b) = lines.iter().position(|l| l.contains("NEXT MOVE") && l.contains("Kua Yu")) {
        assert!(lines[b + 1].contains("tmux"), "{}\n{}", lines[b], lines[b + 1]);
    }
}

/// The working card's words wrap to what the project leaves on their
/// first line, and the card's whole width after it.
#[test]
fn led_words_wrap_past_the_project() {
    use crate::overview::card::wrap;
    let long = "fixing the remaining findings in the render and the nav modules before the next review round";
    let mut rows = families();
    for r in rows.iter_mut().filter(|r| r.split('\x1f').nth(2) == Some("@2")) {
        *r = r.replace("Agent collaboration", "agent-ui/Agent collaboration").replace("running tests", long);
    }
    let f = lay_c(&v_of(rows), &Content::default(), 132, 40);
    let r = rows_of(&f, "@2");
    let i = r.iter().position(|l| l.contains("agent-ui · fixing")).unwrap_or_else(|| panic!("{r:#?}"));
    assert!(r[i + 1].trim_start_matches(['▎', ' ']).starts_with(|c: char| c.is_alphabetic()), "{r:#?}");
    check_bounds("led words", &f);
    // Without a lead, the wrap as it always was.
    assert_eq!(wrap("a b c", 3, 5), vec!["a b".to_string(), "c".to_string()]);
}

/// The project's line never starts a word it would break with under
/// START cells: a word a whole line holds, or one with too few cells beside
/// the project, begins on the next line (the project alone on its own);
/// with room, words still start beside it.
#[test]
fn the_first_word_never_breaks_beside_the_project() {
    use crate::overview::card::wrap_from;
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(wrap_from("Running tests now", 3, 30, 3), s(&["", "Running tests now"]));
    assert_eq!(wrap_from("Supercalifragilisticexpialidocious", 5, 20, 3), s(&["", "Supercalifragilistic", "expialidocious"]));
    assert_eq!(wrap_from("Running tests now", 10, 30, 3), s(&["Running", "tests now"]));
    // A word no line holds, with START cells beside the project: it starts there.
    assert_eq!(wrap_from("Supercalifragilisticexpialidocious", 10, 20, 3), s(&["Supercalif", "ragilisticexpialidoc", "ious"]));
    // One line: the word is cut on it, never an empty line.
    assert!(!wrap_from("Running tests now", 3, 30, 1)[0].is_empty());
}

/// An asking card's label row never draws a project cut under four cells
/// (`a…`, `…`): whole, at least its short form, or none.
#[test]
fn an_asking_cards_project_is_never_a_stub() {
    let v = projected();
    for (w, h) in SIZES.into_iter().chain([(50, 30), (44, 24)]) {
        let f = lay_c(&v, &texts(), w, h);
        if hit(&f, "@3").is_none() {
            continue;
        }
        for l in rows_of(&f, "@3").iter().filter(|l| l.contains("ASKS YOU")) {
            let last = l.split_whitespace().last().unwrap_or("");
            assert!(!last.ends_with('…') || UnicodeWidthStr::width(last) >= 4, "{w}x{h}: {l:?}");
        }
    }
}

/// The renders the report quotes (`cargo test print_project_deck --
/// --ignored --nocapture`).
#[test]
#[ignore]
fn print_project_deck() {
    let v = projected();
    for (w, h) in [(132u16, 40u16), (100, 30)] {
        println!("--- deck {w}x{h}\n{}", text(&lay_c(&v, &texts(), w, h)));
    }
}

// ------------------------------------------------ LEFTOVERS, MACHINE, `/`

/// A content with LEFTOVERS (`n` rows, the first proven orphaned) and a
/// MACHINE reading.
fn extras(n: usize) -> Content {
    use crate::overview::leftovers::{Row, Summary};
    use crate::overview::machine::{Battery, Machine};
    let mut c = texts();
    let rows: Vec<Row> = (0..n)
        .map(|i| Row { what: format!("pty orphan-{i}"), detail: "zsh · owner gone 2h".into(), why: if i == 0 { String::new() } else { "resumable 40m more".into() }, clean: i == 0 })
        .collect();
    let clean = if n > 0 { vec![("@900".to_string(), "orphan-0".to_string())] } else { vec![] };
    c.left = Some(Summary { rows, live_ptys: 9, busy_ptys: 2, clean, why: if n > 0 { String::new() } else { "nothing to clean up".into() } });
    let gb = 1u64 << 30;
    c.machine = Machine { cpu: Some(23), mem_used: Some(31 * gb), mem_total: Some(48 * gb), battery: Some(Battery { pct: 64, ac: false, charging: false, mins: Some(192) }) };
    c
}

/// LEFTOVERS sit between the deck and the keys, MACHINE on the keys' row,
/// at every size: nothing drawn past the frame, no card under the box,
/// everyone still accounted for.
#[test]
fn leftovers_and_the_machine_line_at_every_size() {
    for v in [v_of(families()), timed(), day(6, 4).0] {
        for n in [0usize, 1, 5] {
            let c = extras(n);
            for (w, h) in SIZES.into_iter().chain([(200, 55), (140, 40), (90, 30)]) {
                let name = format!("{w}x{h} n={n}");
                let f = lay_c(&v, &c, w, h);
                check_bounds(&name, &f);
                check_accounting(&name, &v, &f);
                let lines = ov::plain(&paint(&f));
                let ly = lines.iter().position(|l| l.contains("◌ LEFTOVERS")).unwrap_or_else(|| panic!("{name}: no LEFTOVERS\n{}", lines.join("\n")));
                assert!(lines[usize::from(h) - 1].contains("cpu 23% · mem 31/48G · bat 64% ↓ 3:12"), "{name}: no MACHINE\n{}", lines.join("\n"));
                for hit in &f.hits {
                    assert!(usize::from(hit.y + hit.h) <= ly, "{name}: {hit:?} reaches the LEFTOVERS row {ly}\n{}", lines.join("\n"));
                }
                if n == 0 {
                    assert!(lines[ly].contains("none"), "{name}: {}", lines[ly]);
                } else {
                    assert!(lines[ly].contains("⇧X clean up") || w < 100, "{name}: {}", lines[ly]);
                    assert!(lines[ly..].iter().any(|l| l.contains("orphan-0")), "{name}");
                }
                if h >= ov::AIRY_H && n == 5 {
                    // The label, three rows, the rest counted.
                    assert!(lines[ly].contains("+2 more"), "{name}: {}", lines[ly]);
                    assert!(lines[ly + 3].contains("orphan-2") && !lines.iter().any(|l| l.contains("orphan-3")), "{name}");
                }
                assert_eq!(f.clean.len(), usize::from(n > 0), "{name}");
            }
        }
    }
    // Not read yet: no box at all (the deck as before).
    let v = v_of(families());
    let f = lay(&v, 140, 40);
    assert!(!text(&f).contains("LEFTOVERS"));
    assert_eq!(f.clean_why, "leftovers not read yet");
}

/// The bottom row's other faces: the prompt (its tail when long), a route
/// in flight, the y/n, an outcome.
#[test]
fn the_bottom_row() {
    let v = v_of(families());
    let c = extras(1);
    let at = |b: ov::Bottom, w: u16| {
        let f = ov::layout(&v, &c, w, 40, &ov::Opts { bottom: b, ..opts(None) });
        check_bounds("bottom", &f);
        ov::plain(&paint(&f))[39].clone()
    };
    let l = at(ov::Bottom::Prompt("@k hello".into()), 140);
    assert!(l.contains("/ @k hello▏") && l.contains("⏎ route · esc cancel") && !l.contains("cpu"), "{l}");
    let long = "x".repeat(300) + "END";
    let l = at(ov::Bottom::Prompt(long), 90);
    assert!(l.contains("…") && l.contains("END▏"), "{l}");
    assert!(at(ov::Bottom::Routing("@k hello".into()), 140).contains("routing…"));
    let l = at(ov::Bottom::Confirm(vec![("@9".into(), "orphan-0".into())]), 140);
    assert!(l.contains("clean up 1 orphan pty: orphan-0?") && l.contains("y yes") && l.contains("n no"), "{l}");
    assert!(at(ov::Bottom::Said(ov::Tone::Bad, "no such tab: q".into()), 140).contains("✕ no such tab: q"));
    let l = at(ov::Bottom::Keys, 140);
    assert!(l.contains("/ route") && l.contains("⇧X clean up") && l.contains("cpu 23%"), "{l}");
}

/// Runs the real route executor against `path` (a stub `route` on it) and
/// records the ⇧X cleanups asked for.
#[derive(Default)]
struct RouteFx {
    path: String,
    out: Option<crate::overview::route::Outcome>,
    cleaned: Vec<Vec<(String, String)>>,
}

impl nav::Effects for RouteFx {
    fn go(&mut self, _: &Target) -> Result<(), String> {
        Ok(())
    }
    fn route(&mut self, text: &str) -> Result<(), String> {
        use crate::overview::route;
        let bin = route::find_on("route", &self.path).ok_or("no route on PATH")?;
        self.out = Some(route::run(&bin, Some("/dev/ttys099"), text, Duration::from_secs(10)));
        Ok(())
    }
    fn clean(&mut self, items: &[(String, String)]) -> (ov::Tone, String) {
        self.cleaned.push(items.to_vec());
        (ov::Tone::Good, format!("cleaned up {}", items.len()))
    }
}

/// `/` opens the prompt; what is typed (letters too: no agent selected, a
/// paste kept) goes to route on ⏎, byte for byte on its stdin; its answer
/// stays on the bottom row until the next key; esc cancels without
/// closing.
#[test]
fn slash_hands_the_text_to_route() {
    use crate::overview::route::{self, Outcome};
    let stub = route::tests::stub(0, "Started y in school-sync");
    let v = v_of(families());
    let f = lay_c(&v, &extras(1), 140, 40);
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    let sel = nav.sel.clone();
    let mut fx = RouteFx { path: format!("/nonexistent:{}", stub.display()), ..RouteFx::default() };
    assert!(!nav.act(Key::Char('/'), &shown, now, &mut fx));
    assert_eq!(nav.bottom, ov::Bottom::Prompt(String::new()));
    let text = "@k it's $(touch /nonexistent/x) `x` \"q\" ünï 🙂;|&";
    // Typed one key per read, a typo fixed, then the rest pasted at once.
    for c in "@k itz".chars() {
        assert!(!nav.handle(&[Key::Char(c)], &shown, now, &mut fx));
    }
    assert!(!nav.handle(&[Key::Backspace], &shown, now, &mut fx));
    let rest: Vec<Key> = text["@k it".len()..].chars().map(Key::Char).collect();
    assert!(!nav.handle(&rest, &shown, now, &mut fx), "typing never closes");
    assert_eq!(nav.bottom, ov::Bottom::Prompt(text.into()));
    assert_eq!(nav.sel, sel, "letters typed into the prompt select nobody");
    assert!(!nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(nav.bottom, ov::Bottom::Routing(text.into()));
    assert_eq!(std::fs::read(stub.join("stdin")).unwrap(), text.as_bytes());
    assert_eq!(std::fs::read_to_string(stub.join("argv")).unwrap(), "--client\n/dev/ttys099\n-f\n-\n");
    let out = fx.out.take().unwrap();
    assert_eq!(out, Outcome::Done("Started y in school-sync".into()));
    nav.routed(out);
    assert_eq!(nav.bottom, ov::Bottom::Said(ov::Tone::Good, "route: Started y in school-sync".into()));
    // The next key clears it (and still acts).
    assert!(!nav.act(Key::Tab, &shown, now, &mut fx));
    assert_eq!(nav.bottom, ov::Bottom::Keys);
    // Esc cancels the prompt and keeps the overview open; ^U clears it; an
    // empty ⏎ routes nothing.
    let _ = std::fs::remove_file(stub.join("stdin"));
    assert!(!nav.act(Key::Char('/'), &shown, now, &mut fx));
    assert!(!nav.act(Key::Char('a'), &shown, now, &mut fx));
    assert!(!nav.act(Key::Esc, &shown, now, &mut fx), "esc cancels the prompt, not the overview");
    assert_eq!(nav.bottom, ov::Bottom::Keys);
    assert!(!nav.act(Key::Char('/'), &shown, now, &mut fx));
    assert!(!nav.act(Key::Char('a'), &shown, now, &mut fx));
    assert!(!nav.act(Key::CtrlU, &shown, now, &mut fx));
    assert!(!nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(nav.bottom, ov::Bottom::Keys);
    assert!(!stub.join("stdin").exists(), "nothing was routed");
    // Refused by route: its reason, in red.
    let refuse = route::tests::stub(4, "route: no such tab: q");
    let mut fx = RouteFx { path: refuse.display().to_string(), ..RouteFx::default() };
    for k in [Key::Char('/'), Key::Char('@'), Key::Char('q'), Key::Char(' '), Key::Char('h'), Key::Enter] {
        nav.act(k, &shown, now, &mut fx);
    }
    nav.routed(fx.out.take().unwrap());
    assert_eq!(nav.bottom, ov::Bottom::Said(ov::Tone::Bad, "route: no such tab: q".into()));
    // No route at all: said at once.
    let mut fx = RouteFx { path: "/nonexistent".into(), ..RouteFx::default() };
    for k in [Key::Char('/'), Key::Char('h'), Key::Enter] {
        nav.act(k, &shown, now, &mut fx);
    }
    assert_eq!(nav.bottom, ov::Bottom::Said(ov::Tone::Bad, "no route on PATH".into()));
    let _ = std::fs::remove_dir_all(&stub);
    let _ = std::fs::remove_dir_all(&refuse);
}

/// ⇧X asks first: y cleans up exactly what the frame proved orphaned, n
/// (or anything else) leaves it; with nothing proven it says why and asks
/// nothing. Plain x stays agent x's letter.
#[test]
fn shift_x_asks_then_cleans() {
    let v = v_of(families());
    let f = lay_c(&v, &extras(2), 140, 40);
    let (shown, now) = on_screen(&f);
    let items = vec![("@900".to_string(), "orphan-0".to_string())];
    // ⇧X → y.
    let mut nav = nav_on(&f);
    let mut fx = RouteFx::default();
    assert!(!nav.act(Key::Char('X'), &shown, now, &mut fx));
    assert_eq!(nav.bottom, ov::Bottom::Confirm(items.clone()));
    assert!(!nav.act(Key::Char('y'), &shown, now, &mut fx));
    assert_eq!(fx.cleaned, vec![items.clone()]);
    assert_eq!(nav.bottom, ov::Bottom::Said(ov::Tone::Good, "cleaned up 1".into()));
    // ⇧X → n: nothing cleaned; neither y nor n selected an agent.
    let mut nav = nav_on(&f);
    let sel = nav.sel.clone();
    let mut fx = RouteFx::default();
    assert!(!nav.act(Key::Char('X'), &shown, now, &mut fx));
    assert!(!nav.act(Key::Char('n'), &shown, now, &mut fx));
    assert!(fx.cleaned.is_empty());
    assert_eq!(nav.bottom, ov::Bottom::Said(ov::Tone::Warn, "left as is".into()));
    assert_eq!(nav.sel, sel);
    // ⇧X → esc: left as is, the overview stays open.
    assert!(!nav.act(Key::Char('X'), &shown, now, &mut fx));
    assert!(!nav.act(Key::Esc, &shown, now, &mut fx));
    assert!(fx.cleaned.is_empty());
    // Nothing proven: why, no question.
    let g = lay_c(&v, &extras(0), 140, 40);
    let (gs, gn) = on_screen(&g);
    let mut nav = nav_on(&g);
    assert!(!nav.act(Key::Char('X'), &gs, gn, &mut fx));
    assert_eq!(nav.bottom, ov::Bottom::Said(ov::Tone::Warn, "nothing to clean up".into()));
    assert!(fx.cleaned.is_empty());
    // Plain x: a letter as before (selects or goes; never a cleanup).
    let mut nav = nav_on(&f);
    let _ = nav.act(Key::Char('x'), &shown, now, &mut fx);
    assert!(fx.cleaned.is_empty() && !matches!(nav.bottom, ov::Bottom::Confirm(_)));
}

/// A multi-line paste into `/`: a bracketed one goes in as is (newlines
/// and tabs kept, shown as marks on the one line) and is sent byte for
/// byte on ⏎; an unbracketed one (a burst) keeps its ⏎s and ⇥s as text,
/// never sending halfway.
#[test]
fn a_multi_line_paste_is_one_ask() {
    use crate::overview::route;
    let stub = route::tests::stub(0, "Started");
    let v = v_of(families());
    let f = lay_c(&v, &extras(1), 140, 40);
    let (shown, now) = on_screen(&f);
    let mut fx = RouteFx { path: stub.display().to_string(), ..RouteFx::default() };
    // Bracketed.
    let mut nav = nav_on(&f);
    nav.paste("no prompt: dropped");
    assert_eq!(nav.bottom, ov::Bottom::Keys);
    nav.act(Key::Char('/'), &shown, now, &mut fx);
    let text = "@k first line\nsecond\tcol\nthird";
    nav.paste(text);
    assert_eq!(nav.bottom, ov::Bottom::Prompt(text.into()));
    let fr = ov::layout(&v, &extras(1), 140, 40, &ov::Opts { bottom: nav.bottom.clone(), ..opts(None) });
    let l = ov::plain(&paint(&fr))[39].clone();
    assert!(l.contains("/ @k first line↵second⇥col↵third▏"), "{l}");
    assert!(fx.out.is_none(), "a pasted newline sends nothing");
    nav.act(Key::Enter, &shown, now, &mut fx);
    assert_eq!(std::fs::read(stub.join("stdin")).unwrap(), text.as_bytes());
    // Unbracketed: one burst of keys, ⏎ and ⇥ in it.
    let mut nav = nav_on(&f);
    let mut fx = RouteFx { path: stub.display().to_string(), ..RouteFx::default() };
    nav.act(Key::Char('/'), &shown, now, &mut fx);
    let mut keys: Vec<Key> = "@k one".chars().map(Key::Char).collect();
    keys.push(Key::Enter);
    keys.extend("two".chars().map(Key::Char));
    keys.push(Key::Tab);
    keys.extend("x".chars().map(Key::Char));
    assert!(!nav.handle(&keys, &shown, now, &mut fx));
    assert_eq!(nav.bottom, ov::Bottom::Prompt("@k one\ntwo\tx".into()));
    assert!(fx.out.is_none());
    // A ⏎ typed on its own later sends it all.
    nav.handle(&[Key::Enter], &shown, now + Duration::from_secs(1), &mut fx);
    assert_eq!(std::fs::read(stub.join("stdin")).unwrap(), b"@k one\ntwo\tx");
    let _ = std::fs::remove_dir_all(&stub);
}

/// Bracketed paste split from the keys, across reads and markers cut in
/// two; never stuck: an end marker that never comes, a held prefix, a
/// paste too big for one piece.
#[test]
fn paste_markers_split_across_reads() {
    use nav::{Chunk, PasteSplit, HOLD_WAIT, PASTE_IDLE, PASTE_MAX};
    let t = Instant::now();
    let mut p = PasteSplit::default();
    assert_eq!(p.feed(b"ab\x1b[200~x\ny\x1b[201~c", t), vec![Chunk::Keys(b"ab".to_vec()), Chunk::Paste("x\ny".into()), Chunk::Keys(b"c".to_vec())]);
    assert_eq!(p.deadline(), None);
    // The paste spans reads; its end marker is cut.
    assert_eq!(p.feed(b"\x1b[200~one\r", t), vec![]);
    assert!(p.open());
    assert_eq!(p.feed(b"two\x1b[20", t), vec![]);
    assert_eq!(p.feed(b"1~z", t), vec![Chunk::Paste("one\rtwo".into()), Chunk::Keys(b"z".to_vec())]);
    assert!(!p.open());
    // A start marker cut after its third byte waits; a lone ESC never does.
    assert_eq!(p.feed(b"q\x1b[2", t), vec![Chunk::Keys(b"q".to_vec())]);
    assert_eq!(p.feed(b"00~hi\x1b[201~", t), vec![Chunk::Paste("hi".into())]);
    assert_eq!(p.feed(b"\x1b", t), vec![Chunk::Keys(b"\x1b".to_vec())]);
    assert_eq!(p.feed(b"\x1b[A", t), vec![Chunk::Keys(b"\x1b[A".to_vec())]);
    // A held prefix with nothing after it: keys after HOLD_WAIT, on the
    // clock alone (no keypress needed).
    assert_eq!(p.feed(b"\x1b[20", t), vec![]);
    assert_eq!(p.deadline(), Some(t + HOLD_WAIT));
    assert_eq!(p.expire(t), vec![]);
    assert_eq!(p.expire(t + HOLD_WAIT), vec![Chunk::Keys(b"\x1b[20".to_vec())]);
    assert!(!p.open());
    // A paste whose end never comes: ended PASTE_IDLE after its last byte
    // (a cut end marker's bytes kept as text); esc works again.
    assert_eq!(p.feed(b"\x1b[200~lost", t), vec![]);
    assert_eq!(p.feed(b" more\x1b[2", t + PASTE_IDLE / 2), vec![]);
    assert_eq!(p.expire(t + PASTE_IDLE), vec![], "idle counts from the last byte");
    assert_eq!(p.expire(t + PASTE_IDLE / 2 + PASTE_IDLE), vec![Chunk::Paste("lost more\x1b[2".into())]);
    assert_eq!(p.feed(b"\x1b", t + 3 * PASTE_IDLE), vec![Chunk::Keys(b"\x1b".to_vec())]);
    // …or, the next bytes coming late, ended before they are read as keys.
    p.feed(b"\x1b[200~old", t);
    assert_eq!(p.feed(b"\x1b", t + 2 * PASTE_IDLE), vec![Chunk::Paste("old".into()), Chunk::Keys(b"\x1b".to_vec())]);
    // Too big: out in pieces of at most PASTE_MAX bytes, none split inside
    // a character.
    let big = "é".repeat(PASTE_MAX);
    let mut got = p.feed(format!("\x1b[200~{big}").as_bytes(), t);
    assert!(!got.is_empty() && got.iter().all(|c| matches!(c, Chunk::Paste(s) if s.len() <= PASTE_MAX && !s.contains('\u{FFFD}'))), "{}", got.len());
    got.extend(p.feed(b"\x1b[201~", t));
    let joined: String = got.iter().map(|c| if let Chunk::Paste(s) = c { s.as_str() } else { "" }).collect();
    assert_eq!(joined, big);
}

/// Route's answer never replaces an open prompt or y/n (it waits, then
/// shows with what closed them), and `/` stays shut while a route is out,
/// whatever the bottom row shows.
#[test]
fn a_route_answer_waits_and_one_route_at_a_time() {
    use crate::overview::route::{self, Outcome};
    let stub = route::tests::stub(0, "Started");
    let v = v_of(families());
    let f = lay_c(&v, &extras(1), 140, 40);
    let (shown, now) = on_screen(&f);
    let mut fx = RouteFx { path: stub.display().to_string(), ..RouteFx::default() };
    let mut nav = nav_on(&f);
    for k in [Key::Char('/'), Key::Char('h'), Key::Enter] {
        nav.act(k, &shown, now, &mut fx);
    }
    assert!(nav.routing());
    assert_eq!(nav.bottom, ov::Bottom::Routing("h".into()));
    // A key clears nothing of it; `/` is refused while out (here: the
    // routing face is left as is) …
    nav.act(Key::Char('/'), &shown, now, &mut fx);
    assert_eq!(nav.bottom, ov::Bottom::Routing("h".into()));
    // … and from any other face too: ⇧X asks, n answers, `/` still shut.
    nav.act(Key::Char('X'), &shown, now, &mut fx);
    assert!(matches!(nav.bottom, ov::Bottom::Confirm(_)));
    // The answer lands under the y/n: held.
    nav.routed(Outcome::Done("Started".into()));
    assert!(!nav.routing());
    assert!(matches!(nav.bottom, ov::Bottom::Confirm(_)), "the y/n stays up");
    nav.act(Key::Char('n'), &shown, now, &mut fx);
    assert_eq!(nav.bottom, ov::Bottom::Said(ov::Tone::Warn, "left as is · route: Started".into()));
    // `/` shut while out, from the Keys face.
    let mut nav = nav_on(&f);
    for k in [Key::Char('/'), Key::Char('h'), Key::Enter] {
        nav.act(k, &shown, now, &mut fx);
    }
    // (The row showing the keys again, the route still out.)
    nav.bottom = ov::Bottom::Keys;
    nav.act(Key::Char('/'), &shown, now, &mut fx);
    assert!(matches!(&nav.bottom, ov::Bottom::Said(ov::Tone::Warn, s) if s.contains("still out")), "{:?}", nav.bottom);
    // The answer lands while a NEW prompt is open: held until it closes.
    nav.routed(Outcome::Kept("k busy; kept".into()));
    nav.act(Key::Char('/'), &shown, now, &mut fx);
    nav.act(Key::Char('z'), &shown, now, &mut fx);
    nav.routed(Outcome::Failed("late".into()));
    assert_eq!(nav.bottom, ov::Bottom::Prompt("z".into()), "the prompt keeps its text");
    nav.act(Key::Esc, &shown, now, &mut fx);
    assert_eq!(nav.bottom, ov::Bottom::Said(ov::Tone::Bad, "route: late".into()));
    let _ = std::fs::remove_dir_all(&stub);
}

/// A popup too small for the bottom row: `/` and ⇧X do nothing (no
/// invisible prompt, no invisible y/n).
#[test]
fn no_bottom_row_no_prompt() {
    let v = v_of(families());
    let f = lay_c(&v, &extras(1), 40, 2);
    assert!(!f.has_bottom);
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    let mut fx = RouteFx::default();
    assert!(!nav.act(Key::Char('/'), &shown, now, &mut fx));
    assert!(!nav.act(Key::Char('X'), &shown, now, &mut fx));
    assert_eq!(nav.bottom, ov::Bottom::Keys);
    let big = lay_c(&v, &extras(1), 140, 40);
    assert!(big.has_bottom);
    // A y/n open when the popup shrinks: cancelled by the next key, never
    // answered by it.
    let (bs, bn) = on_screen(&big);
    nav.act(Key::Char('X'), &bs, bn, &mut fx);
    assert!(matches!(nav.bottom, ov::Bottom::Confirm(_)));
    assert!(!nav.act(Key::Char('y'), &shown, now, &mut fx));
    assert!(fx.cleaned.is_empty(), "y with no question on screen cleans nothing");
    assert_eq!(nav.bottom, ov::Bottom::Said(ov::Tone::Warn, "left as is".into()));
    // A prompt likewise: closed, the key not typed.
    nav.act(Key::Char('/'), &bs, bn, &mut fx);
    assert!(!nav.act(Key::Char('a'), &shown, now, &mut fx));
    assert_eq!(nav.bottom, ov::Bottom::Keys);
}
