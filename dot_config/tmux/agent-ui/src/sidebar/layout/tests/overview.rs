//! THE OVERVIEW (`crate::overview`, ⌥W ⇥): ONE LIST of agents in the ⌥W
//! menu's chrome, by state (WORKING, NEEDS YOU, DONE, then IDLE folded to
//! chips), each a two-row card with what it is doing, its ETR and % done,
//! its working children as rows under it. Never a pane's contents, never a
//! shell. Every agent reachable exactly once (a card, a kid row, a chip, a
//! `+N`, or counted); one dim line per row, never wrapped; the keys (a
//! paste swallowed); nothing panics.

use super::desk::{many, three};
use super::inbox::{ag, built_of, inbox_rows, report};
use super::*;
use crate::insight::AgentText;
use crate::menu::keys::{Key, Mouse};
use crate::menu::letters::Letter;
use crate::overview::feed::Content;
use crate::overview::model::{self, Col};
use crate::overview::nav::{self, Nav, Shown};
use crate::overview::render::{self as ov, Frame as OFrame, HitKind};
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

/// A frame laid out after `off` (the last frame's scroll), `sel` selected.
fn relay(v: &ViewModel, w: u16, h: u16, sel: Option<&str>, off: usize) -> OFrame {
    ov::layout(v, &Content::default(), w, h, &ov::Opts { off, ..opts(sel) })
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

/// The sections top to bottom: WORKING (most recently active first), NEEDS
/// YOU (agent-jump's order), DONE; IDLE last, as chips, never cards. Kids
/// are never cards.
#[test]
fn the_sections_and_their_order() {
    let f = lay(&v_of(families()), 197, 62);
    assert_eq!(f.order, ["@12", "@2", "@11", "@24", "@3", "@23", "@25"], "{}", text(&f));
    let ys: Vec<usize> = ["WORKING", "NEEDS YOU", "DONE", "IDLE"].iter().map(|s| y_of(&f, &format!(" {s} ─"))).collect();
    assert!(ys.windows(2).all(|p| p[0] < p[1]), "{ys:?}\n{}", text(&f));
    for (s, n) in [("WORKING", 3), ("NEEDS YOU", 3), ("DONE", 1), ("IDLE", 6)] {
        let l = &ov::plain(&paint(&f))[y_of(&f, &format!(" {s} ─"))];
        assert!(l.trim_end().trim_end_matches('│').trim_end().ends_with(&format!(" {n}")), "{s}: {l}");
    }
    for k in ["@14", "@22", "@5", "@4", "@13", "@21"] {
        assert_eq!(hit_of(&f, k).kind, HitKind::Chip, "{k} idle: a chip");
    }
    assert!(!f.order.iter().any(|k| k == "@16" || k == "@17"));
    // An empty section has no rule at all.
    let t = text(&lay(&v_of(tabs(1, 3)), 140, 40));
    assert!(t.contains(" WORKING ─") && t.contains(" IDLE ─") && !t.contains("NEEDS YOU") && !t.contains(" DONE ─"), "{t}");
}

/// A working card: row 1 its letter, logo, title, space, ETR, a ten-cell
/// bar and its %; row 2 what it is doing (its report's label, else its
/// last step) and its age. The % lines up down the list.
#[test]
fn a_working_card() {
    let mut rows = families();
    with_eta(&mut rows, "@2", NOW + 720);
    let v = v_of(rows);
    let f = lay_c(&v, &texts(), 132, 40);
    let r = rows_of(&f, "@2");
    let Letter::Single(c) = letter_of(&v, "@2") else { panic!("@2 a single letter") };
    assert!(r[0].contains(&format!(" {c}  ")) && r[0].contains("Agent collaboration"), "{r:?}");
    assert!(r[0].contains(crate::model::Harness::of("", "claude").glyph()), "the harness logo: {r:?}");
    assert!(r[0].contains("main") && r[0].contains("~12m ▰▰▰▰▰▰▰▰▱▱  80%"), "{r:?}");
    assert!(r[1].trim_start().starts_with("running tests") && r[1].trim_end().ends_with("5m"), "{r:?}");
    // No label: the last step.
    assert!(rows_of(&f, "@11")[1].contains("Running cargo test"), "{:?}", rows_of(&f, "@11"));
    // The % column: every working card's ends at the same x.
    let lines = ov::plain(&paint(&f));
    let end = |k: &str| lines[usize::from(hit_of(&f, k).y)].find('%').map(|i| lines[usize::from(hit_of(&f, k).y)][..i].chars().count());
    assert_eq!(end("@2"), end("@12"), "{}", text(&f));
    // The ink: the bar and number in the sidebar's % colour.
    let buf = paint(&f);
    let h = hit_of(&f, "@2");
    let x = lines[usize::from(h.y)][..lines[usize::from(h.y)].find('▰').unwrap()].chars().count() as u16;
    assert_eq!(buf[(x, h.y)].fg, Ink::Pal(crate::sidebar::layout::pct_ink(crate::progress::Cell::Fresh(80), "overlay2").0).color());
    // Over its deadline: `+1m`.
    let mut rows = families();
    with_eta(&mut rows, "@2", NOW - 15);
    let f = lay(&v_of(rows), 132, 40);
    assert!(rows_of(&f, "@2")[0].contains("+1m"), "{:?}", rows_of(&f, "@2"));
}

/// Asking, failed and done cards: row 1 their state in a word where the
/// stat goes; row 2 the question, the reason, the reply's first sentence.
#[test]
fn needs_you_failed_and_done_cards() {
    let v = v_of(families());
    let f = lay_c(&v, &texts(), 132, 40);
    let r = |k: &str| rows_of(&f, k);
    assert!(r("@3")[0].trim_end().ends_with("needs you") && r("@3")[1].contains("Which deck?"), "{:?}", r("@3"));
    assert!(r("@24")[0].trim_end().ends_with("failed") && r("@24")[1].contains("3 tests failed in render.rs"), "{:?}", r("@24"));
    assert!(r("@25")[0].trim_end().ends_with("done") && r("@25")[1].contains("The essay is in.") && !r("@25")[1].contains("second sentence"), "{:?}", r("@25"));
    let buf = paint(&f);
    let h = hit_of(&f, "@3");
    let line = &ov::plain(&buf)[usize::from(h.y)];
    let x = line[..line.find("needs you").unwrap()].chars().count() as u16;
    assert_eq!(buf[(x, h.y)].fg, Ink::Pal("yellow").color());
    // No % on them, no reply body, no "You:".
    assert!(!r("@3")[0].contains('%') && !r("@25")[0].contains('%'));
    let t = text(&f);
    assert!(!t.contains("You:") && !t.contains("second sentence") && !t.contains("# Notes"), "{t}");
}

/// Children fold under their root's card: a row for each one that works
/// or asks (its task, its words, its own ETR and %), the idle ones only
/// counted on row 2; past three, `+N more`. A kid's row goes to the kid.
#[test]
fn children_fold_under_their_card() {
    let v = v_of(families());
    let f = lay(&v, 132, 40);
    let h = hit_of(&f, "@12");
    let lines = ov::plain(&paint(&f));
    let row2 = &lines[usize::from(h.y + 1)];
    assert!(row2.contains("↳ 1 of 2 working ·"), "{row2}");
    let kid = f.hits.iter().find(|k| k.key == "@16").expect("@16's row");
    assert_eq!((kid.kind, kid.y), (HitKind::Kid, h.y + 2));
    let kr = &lines[usize::from(kid.y)];
    assert!(kr.contains("↳ ◐ kid one") && kr.contains("running tests") && kr.contains("40%"), "{kr}");
    assert!(!text(&f).contains("kid two"), "an idle kid is only counted");
    assert!(f.hits.iter().all(|k| k.key != "@17"));
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(kid.x + 3, kid.y), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@16".into(), session: "tmux".into() }]);
    // Six working kids: three rows, then `+3 more`; all on one ground.
    let v = v_of(brood(6));
    let f = lay(&v, 132, 40);
    let h = hit_of(&f, "@500");
    let lines = ov::plain(&paint(&f));
    assert!(lines[usize::from(h.y + 1)].contains("↳ 6 of 6 working"), "{}", text(&f));
    for i in 0..3 {
        assert!(lines[usize::from(h.y) + 2 + i].contains(&format!("kid task {i}")), "{}", text(&f));
    }
    assert!(lines[usize::from(h.y) + 5].contains("↳ +3 more"), "{}", text(&f));
    let buf = paint(&f);
    let bg = buf[(h.x + 3, h.y)].bg;
    for dy in 1..6 {
        assert_eq!(buf[(h.x + 3, h.y + dy)].bg, bg, "row {dy} on the card's ground");
    }
    check_accounting("brood", &v, &f);
}

/// A card standing in for an asking child: it sits in NEEDS YOU, its row 2
/// is the child's question, ⏎ goes to the child, and the child's row says
/// so.
#[test]
fn an_asking_child_raises_its_card() {
    let v = v_of(asking_kid());
    let f = ov::layout(&v, &Content::default(), 132, 40, &opts(Some("@12")));
    let needs = y_of(&f, " NEEDS YOU ─");
    let h = hit_of(&f, "@12");
    assert!(usize::from(h.y) > needs, "{}", text(&f));
    assert_eq!(h.target, Target::Go { win: "@18".into(), session: "tmux".into() }, "the card goes to the child");
    let lines = ov::plain(&paint(&f));
    assert!(lines[usize::from(h.y + 1)].contains("Merge it?"), "{}", text(&f));
    let kid = f.hits.iter().find(|k| k.key == "@18").expect("@18's row");
    assert!(lines[usize::from(kid.y)].contains("needs you") && lines[usize::from(kid.y)].contains("Merge it?"), "{}", lines[usize::from(kid.y)]);
}

/// [`families`] plus an asking tab child (@18) of @12.
fn asking_kid() -> Vec<String> {
    let mut rows = families();
    let tmux = [("space_index", "2"), ("space_color", "#94e2d5")];
    rows.push(ag("tmux", 8, "@18", "needs-input", "Kid asks about the merge", 20, &[("child", "@12"), ("detail_kind", "ask"), ("detail", "Merge it?"), tmux[0], tmux[1]]));
    rows
}

/// Nothing at all: says so; only idle agents: their chips and no cards.
#[test]
fn empty_and_all_idle() {
    let f = lay(&v_of(vec![row("main", 0, "@1", &[("home", "1"), ("space_index", "1")])]), 120, 30);
    assert!(text(&f).contains("no agents running"), "{}", text(&f));
    assert!(f.sel.is_none() && f.order.is_empty() && f.hits.is_empty());
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let mut nav = nav_on(&f);
    for k in [Key::Enter, Key::Down, Key::Tab] {
        assert!(!nav.act(k, &shown, now, &mut fx));
    }
    assert!(fx.went.is_empty());
    let v = v_of(calm(4));
    let f = lay(&v, 120, 30);
    assert!(f.order.is_empty() && f.sel.is_none(), "{:?}", f.order);
    let t = text(&f);
    assert!(t.contains("○ 4 idle") && t.contains(" IDLE ─") && !t.contains("WORKING"), "{t}");
    assert!(f.hits.iter().all(|h| h.kind == HitKind::Chip) && f.hits.len() == 4);
    check_accounting("calm", &v, &f);
}

/// IDLE folds to at most two lines of chips, the rest `+N` (each still a
/// letter away); every idle agent accounted for.
#[test]
fn idle_folds_to_two_lines() {
    let v = v_of(calm(30));
    for w in [60u16, 100, 132, 197] {
        let f = lay(&v, w, 30);
        let lines = ov::plain(&paint(&f));
        let at = y_of(&f, " IDLE ─");
        let chip_rows: Vec<u16> = {
            let mut ys: Vec<u16> = f.hits.iter().filter(|h| h.kind == HitKind::Chip).map(|h| h.y).collect();
            ys.dedup();
            ys
        };
        assert!(!chip_rows.is_empty() && chip_rows.len() <= ov::IDLE_LINES, "{w}: {chip_rows:?}");
        assert!(chip_rows.iter().all(|&y| usize::from(y) > at));
        let last = &lines[usize::from(*chip_rows.last().unwrap())];
        assert!(last.contains("  +"), "{w}: {last}");
        check_accounting("calm30", &v, &f);
        check_bounds("calm30", &f);
    }
    // A letter on an idle agent goes straight there.
    let f = lay(&v, 132, 30);
    let (shown, now) = on_screen(&f);
    let Letter::Single(c) = letter_of(&v, "@105") else { panic!("@105 a single letter") };
    let mut fx = Fx::default();
    assert!(Nav::default().act(Key::Char(c), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@105".into(), session: "main".into() }]);
}

/// Narrow: the bar goes under a card 80 wide (the screen 84: the frame
/// and the card's edges take 4), the space under 60, the ETR under 36;
/// the % stays; still two rows a card; the frame goes under 30 columns or
/// 8 rows.
#[test]
fn narrow_widths_degrade() {
    let mut rows = families();
    with_eta(&mut rows, "@2", NOW + 720);
    let v = v_of(rows);
    for (w, bar, space, etr) in [(132u16, true, true, true), (84, true, true, true), (83, false, true, true), (64, false, true, true), (63, false, false, true), (40, false, false, true), (39, false, false, false), (30, false, false, false)] {
        let f = lay(&v, w, 40);
        check_bounds("narrow", &f);
        check_accounting("narrow", &v, &f);
        let r = rows_of(&f, "@2");
        assert!(r[0].contains("80%"), "{w}: {r:?}");
        assert_eq!(r[0].contains('▰'), bar, "{w} bar: {r:?}");
        assert_eq!(r[0].contains(" main "), space, "{w} space: {r:?}");
        assert_eq!(r[0].contains("~12m"), etr, "{w} etr: {r:?}");
        assert!(r[1].contains("running"), "{w} row 2: {r:?}");
        assert_eq!(hit_of(&f, "@2").h, 2);
        let t = text(&f);
        assert!(t.starts_with("╭─ overview"), "{w}: framed: {t}");
    }
    let f = lay(&v, 29, 40);
    assert!(!text(&f).contains('╭') && text(&f).starts_with(" overview"), "{}", text(&f));
    let f = lay(&v, 80, 7);
    assert!(!text(&f).contains('╭'), "{}", text(&f));
    check_bounds("short", &f);
}

/// A long line is cut with `…`, never wrapped.
#[test]
fn a_long_line_is_cut_never_wrapped() {
    let v = v_of(families());
    let mut c = texts();
    let long = "This opening sentence is far too long for any card on the list to show in full, so it goes on and on and on past the edge of even the widest panel, without wrapping onto another row of it.";
    c.texts.insert("@25".into(), AgentText { final_text: Some(long.into()), last_step: None });
    for (w, h) in SIZES {
        let f = lay_c(&v, &c, w, h);
        let r = rows_of(&f, "@25");
        assert!(r[1].contains('…') && !r[1].contains("another row"), "{w}x{h}: {r:?}");
        assert_eq!(hit_of(&f, "@25").h, 2);
    }
}

/// The selected card is lifted with an edge in its state's colour; the
/// others alternate the zebra's two shades.
#[test]
fn the_selection_and_the_zebra() {
    let v = v_of(families());
    let f = lay(&v, 132, 40);
    assert_eq!(f.sel.as_deref(), Some("@24"));
    let buf = paint(&f);
    let s = hit_of(&f, "@24");
    assert_eq!(buf[(s.x, s.y)].symbol(), "▎");
    assert_eq!(buf[(s.x, s.y)].fg, Ink::Pal("red").color());
    assert_eq!(buf[(s.x + 3, s.y + 1)].bg, Ink::Pal(crate::overview::card::LIFT_BG).color());
    let (a, b) = (hit_of(&f, "@12"), hit_of(&f, "@2"));
    assert_ne!(buf[(a.x + 3, a.y)].bg, buf[(b.x + 3, b.y)].bg, "neighbours apart");
    assert_ne!(buf[(a.x, a.y)].symbol(), "▎");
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

/// No pane: nothing from any terminal, no shell rows (their letters still
/// go there), no spaces shelf.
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

/// More cards than fit: the list scrolls by whole cards to keep the
/// selection in view, says what is out of view, and moves only as far as
/// the selection needs.
#[test]
fn the_list_scrolls_with_the_selection() {
    let v = v_of(tabs(30, 2));
    let (w, h) = (100, 24);
    let mut f = lay(&v, w, h);
    assert_eq!(f.order.len(), 30);
    assert!(text(&f).contains("↓") && text(&f).contains("more"), "{}", text(&f));
    assert_eq!(f.off, 0);
    let mut fx = Fx::default();
    for i in 1..30 {
        let (shown, now) = on_screen(&f);
        let mut nav = nav_on(&f);
        let k = if i % 2 == 0 { Key::Down } else { Key::Tab };
        assert!(!nav.act(k, &shown, now, &mut fx));
        f = relay(&v, w, h, nav.sel.as_deref(), f.off);
        let sel = f.sel.clone().unwrap();
        assert_eq!(sel, f.order[i], "{i}");
        let hh = hit(&f, &sel).unwrap_or_else(|| panic!("{i}: {sel} off screen:\n{}", text(&f)));
        assert_eq!(hh.h, 2, "{i}: whole");
        check_bounds("scroll", &f);
        check_accounting("scroll", &v, &f);
    }
    assert!(f.off > 0 && text(&f).contains("↑"), "{}", text(&f));
    // ↑ moves the selection up the window, not the window.
    let (shown, now) = on_screen(&f);
    let mut nav = nav_on(&f);
    let was = hit_of(&f, f.sel.as_deref().unwrap()).y;
    nav.act(Key::Up, &shown, now, &mut Fx::default());
    let g = relay(&v, w, h, nav.sel.as_deref(), f.off);
    assert_eq!(g.off, f.off);
    assert!(hit_of(&g, nav.sel.as_deref().unwrap()).y < was);
    // ⏎ goes to the selection.
    let (shown, now) = on_screen(&g);
    let mut nav = nav_on(&g);
    let mut fx = Fx::default();
    assert!(nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: g.sel.clone().unwrap(), session: "main".into() }]);
}

/// The window arithmetic itself.
#[test]
fn the_window() {
    // All fit.
    assert_eq!(ov::window(&[1, 2, 2], 5, 0, None), (0, 3));
    // Ten cards of 2 in 9 rows: four, then `↓ more`.
    let hs = [2; 10];
    assert_eq!(ov::window(&hs, 9, 0, Some((0, 0))), (0, 4));
    // The 6th selected: the window starts as late as needed, `↑` taking a row.
    let (off, end) = ov::window(&hs, 9, 0, Some((5, 5)));
    assert!(off <= 5 && end > 5, "{off} {end}");
    // Back up inside the window: it stays.
    assert_eq!(ov::window(&hs, 9, off, Some((off, off))).0, off);
    // At the end: no blank tail.
    let (off, end) = ov::window(&hs, 9, 9, Some((9, 9)));
    assert_eq!(end, 10);
    assert!(off >= 6, "{off}");
    // A block taller than the window still shows (cut).
    assert_eq!(ov::window(&[20], 5, 0, Some((0, 0))), (0, 1));
}

/// ↑ ↓ walk the list without wrapping; ⇥ ⇧⇥ wrap; ← → do nothing.
#[test]
fn the_arrows_and_tab() {
    let f = lay(&v_of(families()), 132, 40);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let mut nav = nav_on(&f);
    let mut go = |k: Key, want: &str| {
        assert!(!nav.act(k, &shown, now, &mut fx));
        assert_eq!(nav.sel.as_deref(), Some(want), "{k:?}");
    };
    go(Key::Up, "@11");
    go(Key::Down, "@24");
    go(Key::Down, "@3");
    go(Key::Char(LEFT), "@3");
    go(Key::Char(RIGHT), "@3");
    go(Key::Tab, "@23");
    go(Key::Tab, "@25");
    go(Key::Tab, "@12");
    go(Key::BackTab, "@25");
    go(Key::Down, "@25");
    go(Key::Up, "@23");
    assert!(fx.went.is_empty(), "moving goes nowhere");
}

/// The default: the first needs-you card, else his own tab's, else the
/// first working card, else the first card; a selection holds while its
/// card is listed.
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
    let f = ov::layout(&v, &Content::default(), 132, 40, &opts(Some("@25")));
    assert_eq!(f.sel.as_deref(), Some("@25"));
    let gone: Vec<String> = families().into_iter().filter(|r| !r.split('\x1f').any(|x| x == "@25")).collect();
    let f = ov::layout(&v_of(gone), &Content::default(), 132, 40, &opts(Some("@25")));
    assert_eq!(f.sel.as_deref(), Some("@24"), "gone: the default");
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
    // ⌥W + letter: straight there.
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(Key::AltW, &shown, now, &mut fx));
    assert!(nav.act(Key::Char(c), &shown, now, &mut fx));
    assert_eq!(fx.went.len(), 1);
    // A letter on nobody says so.
    if let Some(c) = ('a'..='z').find(|c| !f.letters.iter().any(|(l, _)| *l == Letter::Single(*c))) {
        let mut fx = Fx::default();
        let mut nav = Nav::default();
        assert!(!nav.act(Key::Char(c), &shown, now, &mut fx));
        assert!(nav.msg.is_some() && fx.went.is_empty());
    }
}

/// A click on a card, a kid's row or a chip goes there; a release, the
/// wheel, the frame do nothing.
#[test]
fn clicks() {
    let v = v_of(families());
    let f = lay(&v, 132, 40);
    let (shown, now) = on_screen(&f);
    for (k, session, kind) in [("@2", "main", HitKind::Card), ("@14", "tmux", HitKind::Chip)] {
        let h = hit_of(&f, k).clone();
        assert_eq!(h.kind, kind);
        let mut fx = Fx::default();
        assert!(Nav::default().act(click(h.x + h.w - 1, h.y + h.h - 1), &shown, now, &mut fx), "{k}");
        let Target::Go { win, session: s } = &fx.went[0] else { panic!("{:?}", fx.went) };
        assert_eq!(win, k);
        let _ = (s, session);
    }
    let h = hit_of(&f, "@2").clone();
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(Key::Mouse(Mouse { button: 0, col: h.x, row: h.y, press: false }), &shown, now, &mut fx));
    assert!(!nav.act(Key::Mouse(Mouse { button: 64, col: h.x, row: h.y, press: true }), &shown, now, &mut fx));
    assert!(!nav.act(click(f.panel.0, 0), &shown, now, &mut fx));
    assert!(!nav.act(click(f.panel.0, f.height - 2), &shown, now, &mut fx));
    assert!(fx.went.is_empty());
}

/// The top edge counts the sections (and parked); the footer carries the
/// keys; neither is ever cut past the frame.
#[test]
fn the_edges() {
    let f = lay(&v_of(families()), 132, 40);
    let t = text(&f);
    let top = t.lines().next().unwrap();
    assert!(top.trim_start().starts_with("╭─ overview · ◐ 3 working · ◉ 3 need you · ✓ 1 done · ○ 6 idle"), "{top}");
    assert!(top.trim_end().ends_with("─╮"));
    let foot = ov::plain(&paint(&f))[usize::from(f.height - 2)].clone();
    assert!(foot.contains("a-z go") && foot.contains("⏎ open") && foot.contains("esc close"), "{foot}");
    for (name, v) in fixtures() {
        for w in [30u16, 44, 60, 120, 197] {
            let f = lay(&v, w, 30);
            let lines = ov::plain(&paint(&f));
            assert!(lines[0].trim().starts_with("╭─ overview") && lines[0].trim_end().ends_with('╮'), "{name} {w}: {}", lines[0]);
            assert!(lines[usize::from(f.height - 2)].contains("esc close"), "{name} {w}: {}", lines[usize::from(f.height - 2)]);
            let n: Vec<usize> = Col::ALL.iter().map(|c| model::board(&model::prepare(&v)).col(*c).len()).collect();
            if w >= 120 && n[0] == 0 {
                assert!(!lines[0].contains("need"), "{name}: {}", lines[0]);
            }
        }
    }
    // Centred, at most PANEL_MAX wide.
    let f = lay(&v_of(families()), 222, 40);
    assert_eq!(f.panel, ((222 - ov::PANEL_MAX) / 2, ov::PANEL_MAX));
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

/// The insight's text reaches the cards through the feed.
#[test]
fn the_insight_text_reaches_the_cards() {
    let mut v = v_of(families());
    for a in v.spaces.iter_mut().flat_map(|s| s.agents.iter_mut()) {
        if a.window_id == "@25" {
            a.insight = Some(crate::insight::Insight { final_text: Some("Shipped the **fix**. Details follow.".into()), last_step: Some("Editing x.rs".into()), ..Default::default() });
        }
    }
    let tmux = crate::tmux::Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-ov-text-{}", std::process::id()))));
    let mut feed = crate::overview::feed::Feed::bare(tmux, Some(CLIENT.into()), crate::insight::Insights::off());
    let mut c = Content::default();
    feed.content(&v, &mut c);
    assert_eq!(c.texts["@25"].last_step.as_deref(), Some("Editing x.rs"));
    let f = lay_c(&v, &c, 132, 40);
    let r = rows_of(&f, "@25");
    assert!(r[1].contains("Shipped the fix.") && !r[1].contains("Details"), "{r:?}");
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

/// The frames, for a person to look at (writes the review file).
#[test]
#[ignore]
fn overview_frames_for_review() {
    let out = std::env::var("OVERVIEW_FRAMES").expect("OVERVIEW_FRAMES=<file>");
    let mut s = String::new();
    let mut fam = families();
    with_eta(&mut fam, "@2", NOW + 720);
    with_eta(&mut fam, "@16", NOW + 300);
    let sets: Vec<(&str, ViewModel)> = vec![("families", v_of(fam)), ("asking kid", v_of(asking_kid())), ("brood(6)", v_of(brood(6))), ("crowd: 8 more spaces of 9", v_of(crowd(8, 9))), ("calm(12)", v_of(calm(12)))];
    for (name, v) in &sets {
        for (w, h) in [(197, 40), (100, 30), (60, 24), (40, 16)] {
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
