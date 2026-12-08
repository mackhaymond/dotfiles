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
use crate::overview::model::{self, Col};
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

fn lane_of(f: &OFrame, c: Col) -> &ov::Lane {
    f.lanes.iter().find(|l| l.col == c).unwrap_or_else(|| panic!("no {c:?} lane:\n{}", text(f)))
}

/// THE DECK at the popup's real size: WORKING two cards a row in the left
/// two thirds, NEEDS YOU in the right third, each under its header and
/// underline; the landing strip and the NEXT MOVE banner above; DONE and
/// IDLE as one line each at the foot. ⇥ walks working row by row, then
/// needs you.
#[test]
fn the_deck_at_197_by_62() {
    let v = timed();
    let f = lay_c(&v, &texts(), 197, 62);
    let (wk, nd) = (lane_of(&f, Col::Working).clone(), lane_of(&f, Col::Needs).clone());
    assert_eq!((wk.x, wk.w, wk.cols, nd.cols), (2, 128, 2, 1), "{}", text(&f));
    assert_eq!((nd.x, nd.x + nd.w), (132, 195));
    assert_eq!(f.order, ["@12", "@2", "@11", "@24", "@3", "@23"]);
    let lines = ov::plain(&paint(&f));
    let hy = usize::from(wk.y);
    assert!(lines[hy].contains("◐ WORKING  3") && lines[hy].contains("◉ NEEDS YOU  3"), "{}", lines[hy]);
    assert!(lines[hy + 1].trim_start().starts_with("▔▔▔"), "{}", lines[hy + 1]);
    // Two working cards side by side, a third under the first.
    let (a, b, c) = (hit_of(&f, "@12"), hit_of(&f, "@2"), hit_of(&f, "@11"));
    assert_eq!((a.y, b.y, a.x, b.x, a.w), (b.y, a.y, 2, 2 + 63 + 2, 63));
    assert!(c.y > a.y && c.x == a.x);
    // The strip, the banner, the foot.
    let at = |s: &str| y_of(&f, s);
    assert!(at("LANDING") < at("NEXT MOVE") && at("NEXT MOVE") < hy, "{}", text(&f));
    assert!(lines[at("NEXT MOVE")].contains("Broken build failed: “3 tests failed in render.rs”"), "{}", lines[at("NEXT MOVE")]);
    assert!(lines[at("NEXT MOVE") + 1].contains("school · failed") && lines[at("NEXT MOVE") + 1].contains("+2 more need you"), "{}", lines[at("NEXT MOVE") + 1]);
    assert!(lines[at("✓ DONE")].contains("✓ DONE  1") && lines[at("✓ DONE")].contains("Finished essay"), "{}", lines[at("✓ DONE")]);
    assert!(lines[at("○ IDLE")].contains("○ IDLE  6") && at("○ IDLE") == usize::from(f.height) - 2);
    assert!(lines[usize::from(f.height) - 1].contains("esc close"));
    assert_eq!(hit_of(&f, "@25").kind, HitKind::Chip, "done: a chip");
    for k in ["@14", "@22", "@5", "@4", "@13", "@21"] {
        assert_eq!(hit_of(&f, k).kind, HitKind::Chip, "{k} idle: a chip");
    }
    check_accounting("deck", &v, &f);
    check_bounds("deck", &f);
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
    assert!(r[3].contains('▰') && r[3].trim_end().ends_with("~12m   80%"), "{r:?}");
    // No label: the last step. No ETR: `--`, never a blank.
    assert!(rows_of(&f, "@11")[2].contains("Running cargo test"), "{:?}", rows_of(&f, "@11"));
    assert!(rows_of(&f, "@11")[3].trim_end().ends_with("--    ?%"), "{:?}", rows_of(&f, "@11"));
    let kid = f.hits.iter().find(|k| k.key == "@16").unwrap();
    assert!(ov::plain(&paint(&f))[usize::from(kid.y)].contains("~5m  40%"));
    let g = lay(&v_of(families()), 132, 40);
    let kid = g.hits.iter().find(|k| k.key == "@16").unwrap();
    assert!(ov::plain(&paint(&g))[usize::from(kid.y)].trim_end().ends_with("--  40%"), "a kid without an ETR: {}", ov::plain(&paint(&g))[usize::from(kid.y)]);
    let buf = paint(&f);
    let h = hit_of(&f, "@2");
    let line = &ov::plain(&buf)[usize::from(h.y + 3)];
    let x = line[..line.find('▰').unwrap()].chars().count() as u16;
    assert_eq!(buf[(x, h.y + 3)].fg, Ink::Pal(crate::sidebar::layout::pct_ink(crate::progress::Cell::Fresh(80), "overlay2").0).color());
    assert_eq!(buf[(h.x, h.y)].symbol(), "▎");
    assert_eq!(buf[(h.x, h.y)].fg, Ink::Pal("blue").color(), "the rule in working's colour");
    // Over its deadline: `+1m`.
    let mut rows = families();
    with_eta(&mut rows, "@2", NOW - 15);
    let f = lay(&v_of(rows), 132, 40);
    assert!(rows_of(&f, "@2")[3].contains("+1m"), "{:?}", rows_of(&f, "@2"));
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

/// Children ride on their card: a row each for those working or asking
/// (glyph, task, a mini bar, ETR, %), the idle ones counted; past three
/// `+N more`. A kid's row goes to the kid.
#[test]
fn children_fold_under_their_card() {
    let v = timed();
    let f = lay(&v, 132, 40);
    let h = hit_of(&f, "@12");
    let lines = ov::plain(&paint(&f));
    assert!(lines[usize::from(h.y)].contains("↳ 1/2 · 3m"), "{}", lines[usize::from(h.y)]);
    let kid = f.hits.iter().find(|k| k.key == "@16").expect("@16's row");
    assert_eq!((kid.kind, kid.y), (HitKind::Kid, h.y + 4));
    assert_eq!(h.h, 4, "the card's hit stops at its kids");
    let kr = &lines[usize::from(kid.y)];
    assert!(kr.contains("↳ ◐ kid one") && kr.contains("▰▰▰") && kr.contains("~5m") && kr.contains("40%"), "{kr}");
    assert!(lines[usize::from(kid.y) + 1].contains("↳ 1 idle"), "{}", lines[usize::from(kid.y) + 1]);
    assert!(!text(&f).contains("kid two") && f.hits.iter().all(|k| k.key != "@17"));
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(kid.x + 3, kid.y), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@16".into(), session: "tmux".into() }]);
    // Six working kids: three rows, then `+3 more`; all on the card's ground.
    let v = v_of(brood(6));
    let f = lay(&v, 132, 40);
    let h = hit_of(&f, "@500");
    let lines = ov::plain(&paint(&f));
    for i in 0..3 {
        assert!(lines[usize::from(h.y) + 4 + i].contains(&format!("kid task {i}")), "{}", text(&f));
    }
    assert!(lines[usize::from(h.y) + 7].contains("↳ +3 more"), "{}", text(&f));
    let buf = paint(&f);
    for dy in 0..8 {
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
    assert_eq!(f.slot("@12").map(|s| f.lanes[s.lane].col), Some(Col::Needs), "{}", text(&f));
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
        let r = f.pics.iter().find(|p| p.pic == Pic::Rule(Ink::Pal(if f.slot(&h.key).map(|s| f.lanes[s.lane].col) == Some(Col::Working) { "blue" } else { "red" })) && p.x == h.x && p.y == h.y);
        let r = r.or_else(|| f.pics.iter().find(|p| matches!(p.pic, Pic::Rule(_)) && p.x == h.x && p.y == h.y)).unwrap_or_else(|| panic!("{}: no rule", h.key));
        assert!((r.w, r.h >= h.h) == (1, true), "{}: {r:?}", h.key);
    }
    let bars: Vec<&pics::Placed> = f.pics.iter().filter(|p| matches!(p.pic, Pic::Bar { .. })).collect();
    assert!(bars.len() >= 3, "{bars:?}");
    for p in f.pics.iter().filter(|p| !matches!(p.pic, Pic::Axis { .. })) {
        for y in p.y..p.y + p.h {
            for x in p.x..p.x + p.w {
                let g = glyphs[(x, y)].symbol();
                assert!([pics::RULE_GLYPH, pics::FILL_GLYPH, pics::ROOM_GLYPH, pics::UNDER_GLYPH].contains(&g), "({x},{y}) under {p:?}: {g:?}");
                assert_eq!((with[(x, y)].symbol(), with[(x, y)].bg), (" ", glyphs[(x, y)].bg), "blanked to its ground");
            }
        }
    }
    // @2's bar: done 80%, its pace somewhere before the end, over its glyphs.
    let h = hit_of(&f, "@2");
    let b = bars.iter().find(|p| p.y == h.y + 3 && p.x == h.x + 2).expect("@2's bar");
    let Pic::Bar { done, pace, .. } = &b.pic else { unreachable!() };
    assert_eq!(*done, Some(800));
    assert!(pace.is_some_and(|p| p > 0 && p < 1000), "{pace:?}");
    assert_eq!(usize::from(b.w), 63 - 3 - crate::overview::card::STAT_W);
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
    let v = v_of(calm(4));
    let f = lay(&v, 120, 30);
    let t = text(&f);
    assert!(t.contains("nobody is working or waiting on you") && t.contains("○ IDLE  4") && !t.contains("WORKING"), "{t}");
    assert!(f.hits.iter().all(|h| h.kind == HitKind::Chip) && f.hits.len() == 4 && f.sel.is_none());
    check_accounting("calm", &v, &f);
    let v = v_of(tabs(4, 1));
    let f = lay(&v, 197, 62);
    assert_eq!(f.lanes.len(), 1);
    assert_eq!((lane_of(&f, Col::Working).w, lane_of(&f, Col::Working).cols), (193, 3));
    assert!(!text(&f).contains("NEXT MOVE"));
    let asks: Vec<String> = families().into_iter().map(|r| r.replace("running", "idle")).collect();
    let f = lay(&v_of(asks), 197, 62);
    assert_eq!(f.lanes.iter().map(|l| (l.col, l.w)).collect::<Vec<_>>(), [(Col::Needs, 193)]);
    assert!(!text(&f).contains("LANDING") && text(&f).contains("NEXT MOVE"));
}

/// Narrow: one card column, the lanes stacked (NEEDS YOU on top); ↓ off
/// its last card goes on into WORKING. Short: no strip, then no banner.
#[test]
fn narrow_stacks_the_lanes() {
    let v = timed();
    for w in [60u16, 80, 100, 109] {
        let f = lay(&v, w, 40);
        let (nd, wk) = (lane_of(&f, Col::Needs).clone(), lane_of(&f, Col::Working).clone());
        assert!(nd.y < wk.y && nd.x == wk.x && nd.cols == 1 && wk.cols == 1, "{w}: {:?}", f.lanes);
        assert!(nd.h <= (nd.h + wk.h) / 2 + 1);
        check_bounds("narrow", &f);
        check_accounting("narrow", &v, &f);
        assert!(rows_of(&f, "@24")[0].contains("failed"));
    }
    let f = lay(&v, 80, 40);
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    assert_eq!(nav.sel.as_deref(), Some("@24"));
    let mut fx = Fx::default();
    for want in ["@3", "@23", "@12"] {
        nav.act(Key::Down, &shown, now, &mut fx);
        assert_eq!(nav.sel.as_deref(), Some(want));
    }
    nav.act(Key::Up, &shown, now, &mut fx);
    assert_eq!(nav.sel.as_deref(), Some("@23"));
    // Too short for both stacked: NEEDS YOU alone (WORKING a letter away),
    // its card whole, no `↑` on top of `↓`.
    for h in [15u16, 16, 18, 20] {
        let f = ov::layout(&v, &Content::default(), 80, h, &opts(Some("@3")));
        if h < 18 {
            assert_eq!(f.lanes.iter().map(|l| l.col).collect::<Vec<_>>(), [Col::Needs], "{h}:\n{}", text(&f));
        }
        assert!(hit_of(&f, "@3").h >= 4, "{h}:\n{}", text(&f));
        check_accounting("short", &v, &f);
    }
    // At 110 two columns fit: side by side again.
    let f = lay(&v, 114, 40);
    assert_eq!(lane_of(&f, Col::Needs).y, lane_of(&f, Col::Working).y);
    let t = |h: u16| text(&lay(&v, 120, h));
    assert!(t(22).contains("LANDING") && !t(21).contains("LANDING") && t(21).contains("NEXT MOVE"));
    assert!(t(14).contains("NEXT MOVE") && !t(13).contains("NEXT MOVE"));
    assert!(t(13).contains("WORKING"));
}

/// ← → ↑ ↓ walk the grid, crossing into the lane beside it at an edge;
/// ⇥ ⇧⇥ walk every card and wrap.
#[test]
fn the_arrows_and_tab() {
    let f = lay(&v_of(families()), 197, 62);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let mut nav = nav_on(&f);
    assert_eq!(nav.sel.as_deref(), Some("@24"));
    let mut go = |k: Key, want: &str| {
        assert!(!nav.act(k, &shown, now, &mut fx));
        assert_eq!(nav.sel.as_deref(), Some(want), "{k:?}");
    };
    go(Key::Char(RIGHT), "@24");
    go(Key::Char(LEFT), "@2");
    go(Key::Char(LEFT), "@12");
    go(Key::Char(LEFT), "@12");
    go(Key::Down, "@11");
    go(Key::Down, "@11");
    go(Key::Char(RIGHT), "@3");
    go(Key::Up, "@24");
    go(Key::Down, "@3");
    go(Key::Down, "@23");
    go(Key::Down, "@23");
    go(Key::Up, "@3");
    go(Key::Char(LEFT), "@11");
    go(Key::Up, "@12");
    go(Key::Char(RIGHT), "@2");
    go(Key::Down, "@11");
    go(Key::Tab, "@24");
    go(Key::BackTab, "@11");
    go(Key::Tab, "@24");
    go(Key::Tab, "@3");
    go(Key::Tab, "@23");
    go(Key::Tab, "@12");
    assert!(fx.went.is_empty(), "moving goes nowhere");
}

/// ← → into the other lane land on the card drawn beside, not the same
/// row number (the lanes scroll apart).
#[test]
fn across_lanes_by_what_is_on_screen() {
    let mut rows = tabs(12, 0);
    for (i, id) in ["@900", "@901", "@902"].iter().enumerate() {
        rows.push(ag("main", 60 + i as u32, id, "needs-input", &format!("asks {i}"), 30, &[("detail_kind", "ask"), ("detail", "Which?"), ("space_index", "1")]));
    }
    let v = v_of(rows);
    let (w, h) = (197u16, 40u16);
    // Scroll WORKING to its last row.
    let mut f = ov::layout(&v, &Content::default(), w, h, &opts(Some("@311")));
    f = ov::layout(&v, &Content::default(), w, h, &ov::Opts { offs: f.offs, ..opts(Some("@311")) });
    assert!(f.offs[0] > 0, "{}", text(&f));
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    nav.act(Key::Char(RIGHT), &shown, now, &mut Fx::default());
    let to = nav.sel.clone().unwrap();
    let (a, b) = (hit_of(&f, "@311"), hit_of(&f, &to));
    assert!(f.slot(&to).map(|s| f.lanes[s.lane].col) == Some(Col::Needs), "{to}");
    assert!(f.grid.iter().filter(|o| f.lanes[o.lane].col == Col::Needs).all(|o| hit(&f, &o.key).is_none_or(|h| h.y.abs_diff(a.y) >= b.y.abs_diff(a.y))), "{to} is the nearest drawn");
}

/// More cards than fit: each lane scrolls by whole rows to keep the
/// selection in view, says what is out of view, and moves only as far as
/// the selection needs; the other lane keeps its own.
#[test]
fn a_lane_scrolls_with_the_selection() {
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
        let k = if i % 2 == 0 { Key::Down } else { Key::Tab };
        assert!(!nav.act(k, &shown, now, &mut fx));
        f = ov::layout(&v, &Content::default(), w, h, &ov::Opts { offs: f.offs, ..opts(nav.sel.as_deref()) });
        let sel = f.sel.clone().unwrap();
        assert_eq!(sel, f.order[i], "{i}");
        let hh = hit(&f, &sel).unwrap_or_else(|| panic!("{i}: {sel} off screen:\n{}", text(&f)));
        assert!(hh.h >= 4, "{i}: whole: {hh:?}");
        check_bounds("scroll", &f);
        check_accounting("scroll", &v, &f);
    }
    assert!(f.offs[0] > 0 && text(&f).contains("↑"), "{}", text(&f));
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

/// The window arithmetic itself.
#[test]
fn the_window() {
    assert_eq!(ov::window(&[1, 2, 2], 5, 0, None), (0, 3));
    let hs = [2; 10];
    assert_eq!(ov::window(&hs, 9, 0, Some((0, 0))), (0, 4));
    let (off, end) = ov::window(&hs, 9, 0, Some((5, 5)));
    assert!(off <= 5 && end > 5, "{off} {end}");
    assert_eq!(ov::window(&hs, 9, off, Some((off, off))).0, off);
    let (off, end) = ov::window(&hs, 9, 9, Some((9, 9)));
    assert_eq!(end, 10);
    assert!(off >= 6, "{off}");
    assert_eq!(ov::window(&[20], 5, 0, Some((0, 0))), (0, 1));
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
    assert_eq!(pick(calm_fam.clone(), Some("@14")).as_deref(), Some("@12"), "his own idle tab is a chip: the first working");
    assert_eq!(pick(calm_fam, Some("@nowhere")).as_deref(), Some("@12"));
    let v = v_of(families());
    let f = ov::layout(&v, &Content::default(), 132, 40, &opts(Some("@3")));
    assert_eq!(f.sel.as_deref(), Some("@3"));
    let f = ov::layout(&v, &Content::default(), 132, 40, &opts(Some("@25")));
    assert_eq!(f.sel.as_deref(), Some("@24"), "a done chip is no card: the default");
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
    // A done or idle agent's letter: straight there.
    let Letter::Single(d) = letter_of(&v, "@25") else { panic!("@25 has a single letter") };
    let mut fx = Fx::default();
    assert!(Nav::default().act(Key::Char(d), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@25".into(), session: "school".into() }]);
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
    for (k, kind) in [("@2", HitKind::Card), ("@3", HitKind::Card), ("@16", HitKind::Kid), ("@14", HitKind::Chip), ("@25", HitKind::Chip)] {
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

/// A long line is cut with `…`, never wrapped; a question wraps to two
/// lines at most.
#[test]
fn a_long_line_is_cut_never_wrapped() {
    let mut rows = families();
    let long = "This label is far too long for any card on the deck to show in full so it goes on and on past the edge of even the widest card on the widest screen anybody owns, without ever wrapping onto another row";
    let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some("@2")).unwrap();
    rows[i] = rows[i].replace("running tests", long);
    let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some("@3")).unwrap();
    rows[i] = rows[i].replace("Which deck?", long);
    let v = v_of(rows);
    // (Tall enough for a whole card in each stacked lane.)
    for (w, h) in SIZES.into_iter().filter(|s| s.1 >= 30) {
        let f = ov::layout(&v, &Content::default(), w, h, &opts(Some("@2")));
        let r = rows_of(&f, "@2");
        assert!(r[2].contains('…') && !r[2].contains("another row"), "{w}x{h}: {r:?}");
        let f = ov::layout(&v, &Content::default(), w, h, &opts(Some("@3")));
        let q = rows_of(&f, "@3");
        assert_eq!(q.len(), 5, "{w}x{h}: {q:?}");
        assert!(q[4].contains('…'), "{w}x{h}: {q:?}");
    }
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
    let sets: Vec<(&str, ViewModel)> = vec![("families (ETRs)", timed()), ("asking kid", v_of(asking_kid())), ("brood(6)", v_of(brood(6))), ("crowd: 8 more spaces of 9", v_of(crowd(8, 9))), ("tabs(4, 1): working only", v_of(tabs(4, 1))), ("calm(12)", v_of(calm(12)))];
    for (name, v) in &sets {
        for (w, h) in [(197, 62), (132, 40), (80, 30), (60, 24)] {
            let f = lay_c(v, &texts(), w, h);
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
