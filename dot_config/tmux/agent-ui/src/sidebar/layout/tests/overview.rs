//! THE OVERVIEW (`crate::overview`, ⌥W ⇥): NEEDS YOU first, then every
//! agent and shell exactly once, drawn or counted, at every size, over the
//! full width; every line and hit inside the screen; navigation moves,
//! letters select, ⏎ and a click go to the right window; nothing panics at
//! 1 x 1 or 500 x 200.

use super::desk::{many, three};
use super::inbox::{ag, built_of, inbox_rows};
use super::*;
use crate::bands::BandOpts;
use crate::menu::keys::{Key, Mouse};
use crate::menu::letters::Letter;
use crate::overview::model;
use crate::overview::nav::{self, Dir, Nav, Shown};
use std::time::{Duration, Instant};
use crate::overview::render::{self as ov, Frame as OFrame};
use std::collections::BTreeMap;

const SIZES: [(u16, u16); 6] = [(200, 55), (140, 40), (100, 30), (120, 32), (250, 70), (60, 30)];

/// The inbox fixture plus a family in tmux (@16 and @17, kids of @12) and a
/// second asking agent in school.
fn families() -> Vec<String> {
    let tmux = [("space_index", "2"), ("space_color", "#94e2d5")];
    let school = [("space_index", "3"), ("space_color", "#f5c2e7")];
    let mut rows = inbox_rows();
    rows.push(ag("tmux", 6, "@16", "running", "kid one", 100, &[("child", "@12"), tmux[0], tmux[1]]));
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
            rows.push(ag(&sess, i as u32, &id, st, &title, 60 * i as i64, &more));
        }
        rows.push(row(&sess, per as u32 + 1, &format!("@{}", 1000 + s * 100 + 99), &[("path", "/x/sh"), sp[0], sp[1]]));
    }
    rows
}

/// Every fixture, both views: (name, view).
fn fixtures() -> Vec<(String, ViewModel)> {
    let sets: Vec<(&str, Vec<String>)> =
        vec![("inbox", inbox_rows()), ("three", three()), ("families", families()), ("many5", many(5)), ("many14", many(14)), ("crowd", crowd(8, 9))];
    let mut out = Vec::new();
    for (name, rows) in sets {
        for opt in ["inbox", "spaces"] {
            out.push((format!("{name}/{opt}"), built_of(rows.clone(), ("@2", "main"), "all", opt)));
        }
    }
    // A scoped sidebar: the right side is every space all the same.
    out.push(("families/scoped".into(), built_of(families(), ("@2", "main"), "space", "spaces")));
    out
}

fn lay(v: &ViewModel, w: u16, h: u16) -> OFrame {
    ov::layout(v, w, h, &ov::Opts::default())
}

fn paint(f: &OFrame, sel: Option<&str>) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, f.width, f.height));
    ov::paint(f, sel, &mut buf);
    buf
}

fn bo(v: &ViewModel) -> BandOpts {
    BandOpts { now: NOW as f64, fold_after: crate::view::FOLD_AFTER_DEFAULT, stale_after: crate::view::STALE_AFTER_DEFAULT, shells: v.shells }
}

/// Every agent and shell on the right exactly once (drawn, folded or
/// counted on a `… N more` line), nobody else.
fn check_accounting(name: &str, v: &ViewModel, f: &OFrame) {
    let p = model::prepare(v);
    let want: BTreeMap<String, usize> = model::want(&p, bo(&p)).into_iter().map(|(_, w)| (w, 1)).collect();
    let mut got: BTreeMap<String, usize> = BTreeMap::new();
    for c in &f.covers {
        *got.entry(c.1.clone()).or_default() += 1;
    }
    let text = || ov::plain(&paint(f, None)).join("\n");
    assert_eq!(got, want, "{name} {}x{} ({:?}):\n{}", f.width, f.height, f.step, text());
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

#[test]
fn every_agent_is_drawn_or_counted_once_at_every_size() {
    for (name, v) in fixtures() {
        for (w, h) in SIZES.into_iter().chain([(101, 31), (160, 45), (100, 60), (300, 30)]) {
            let f = lay(&v, w, h);
            check_bounds(&name, &f);
            check_accounting(&name, &v, &f);
        }
    }
}

#[test]
fn the_crowd_is_cut_and_counted() {
    let v = built_of(crowd(8, 9), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 100, 30);
    assert_eq!(f.step, Some(ov::Step::Cut));
    let t = ov::plain(&paint(&f, None)).join("\n");
    assert!(t.contains(" more"), "{t}");
    check_accounting("crowd", &v, &f);
    // Roomy: the big screen gets full cards for a small day.
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    assert_eq!(lay(&v, 200, 55).step, Some(ov::Step::Full));
}

#[test]
fn regions_follow_the_space_order_with_desk_and_parked() {
    let v = built_of(three(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 200, 55);
    assert_eq!(f.titles, ["NEEDS YOU", "1 main", "DESK", "2 tmux", "3 school", "PARKED"]);
    // Pins sit in their space's region: @5 is drawn in 1 main's region.
    let t = ov::plain(&paint(&f, None)).join("\n");
    assert!(t.contains("PINNED"), "{t}");
}

#[test]
fn nothing_panics_at_any_size() {
    let vs = [built_of(crowd(8, 9), ("@2", "main"), "all", "spaces"), built_of(families(), ("@2", "main"), "all", "inbox")];
    for v in &vs {
        for (w, h) in [(1, 1), (0, 0), (2, 1), (500, 200), (41, 3), (99, 29), (100, 29), (99, 30), (100, 30), (43, 200)] {
            let f = lay(v, w, h);
            check_bounds("tiny", &f);
            let _ = paint(&f, f.hits.first().map(|h| h.key.as_str()));
        }
        for w in (1..=260).step_by(29) {
            for h in (1..=80).step_by(13) {
                let f = lay(v, w, h);
                check_bounds("sweep", &f);
                let _ = paint(&f, None);
            }
        }
    }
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

/// `f` on screen (long enough that every cell has settled), and a clock
/// past the guard.
fn on_screen(f: &OFrame) -> (Shown, Instant) {
    let mut s = Shown::default();
    let t = Instant::now();
    s.show(f.clone(), t);
    (s, t + std::time::Duration::from_secs(1))
}

fn click(x: u16, y: u16) -> Key {
    Key::Mouse(Mouse { button: 0, col: x, row: y, press: true })
}

#[test]
fn arrows_move_to_the_nearest_card_that_way() {
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 200, 55);
    for cur in &f.hits {
        for d in [Dir::Up, Dir::Down, Dir::Left, Dir::Right] {
            if let Some(n) = nav::nearest(cur, d, &f.hits) {
                let ok = match d {
                    Dir::Down => n.y >= cur.y + cur.nav_h,
                    Dir::Up => n.y + n.nav_h <= cur.y,
                    Dir::Right => n.x >= cur.x + cur.w,
                    Dir::Left => n.x + n.w <= cur.x,
                };
                assert!(ok, "{d:?} from {cur:?} went to {n:?}");
            }
        }
    }
    // Down stays in its column while anything there is below.
    let overlaps = |a: &ov::Hit, b: &ov::Hit| a.x < b.x + b.w && b.x < a.x + a.w;
    for cur in &f.hits {
        if f.hits.iter().any(|h| h.y >= cur.y + cur.nav_h && overlaps(h, cur)) {
            let n = nav::nearest(cur, Dir::Down, &f.hits).expect("one below");
            assert!(overlaps(n, cur), "down from {cur:?} left its column for {n:?}");
        }
    }
    let (shown, now) = on_screen(&f);
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    assert_eq!(nav.sel.as_deref(), Some("needs:@3"), "starts on the first NEEDS YOU row");
    let first = hit_of(&f, "@2").clone();
    let mut fx = Fx::default();
    // In tmux: @11's card, then @12's, its kids' rows (@16, @17), and back up.
    nav.sel = Some("@11".into());
    for want in ["@12", "@16", "@17"] {
        assert!(!nav.act(Key::Down, &shown, now, &mut fx));
        assert_eq!(nav.sel.as_deref(), Some(want));
    }
    for want in ["@16", "@12", "@11"] {
        assert!(!nav.act(Key::Up, &shown, now, &mut fx));
        assert_eq!(nav.sel.as_deref(), Some(want));
    }
    nav.sel = Some("@2".into());
    // Right goes to another column; left comes back.
    assert!(!nav.act(Key::Char(crate::review::view::RIGHT), &shown, now, &mut fx));
    let right = hit_of(&f, nav.sel.as_deref().unwrap()).clone();
    assert!(right.x >= first.x + first.w, "{right:?}");
    assert!(!nav.act(Key::Char(crate::review::view::LEFT), &shown, now, &mut fx));
    assert!(hit_of(&f, nav.sel.as_deref().unwrap()).x < right.x);
    assert!(fx.went.is_empty(), "moving goes nowhere");
}

#[test]
fn letters_are_always_agents() {
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 200, 55);
    let (shown, now) = on_screen(&f);
    // h j k l and q are letters like any other: k is @14's here, q is @22's.
    for (c, win) in [('k', "@14"), ('q', "@22")] {
        assert_eq!(hit_of(&f, win).letter, Some(Letter::Single(c)));
        let mut nav = Nav::default();
        nav.settle(&f, Some("@2"));
        let mut fx = Fx::default();
        assert!(!nav.act(Key::Char(c), &shown, now, &mut fx), "{c} selects, never closes");
        assert_eq!(nav.sel.as_deref(), Some(win));
        assert!(fx.went.is_empty());
    }
    // @12's letter, typed: @12 selected; ⏎: go to @12 in tmux, and close.
    let Some(Letter::Single(c)) = hit_of(&f, "@12").letter else { panic!("@12 has a single letter") };
    let mut nav = Nav::default();
    let mut fx = Fx::default();
    assert!(!nav.act(Key::Char(c), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@12"));
    assert!(nav.act(Key::Enter, &shown, now, &mut fx), "⏎ closes");
    assert_eq!(fx.went, [Target::Go { win: "@12".into(), session: "tmux".into() }]);
    // ⌥W + letter: straight there, drawn or not.
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(Key::AltW, &shown, now, &mut fx));
    assert!(nav.act(Key::Char(c), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@12".into(), session: "tmux".into() }]);
    // A shell's hit: ⏎ is its Shell target.
    let s15 = hit_of(&f, "@15").clone();
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    nav.sel = Some("@15".into());
    assert!(nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(fx.went, [s15.target]);
}

#[test]
fn a_letter_not_drawn_goes_straight_there() {
    let v = built_of(crowd(8, 9), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 100, 30);
    let drawn: Vec<&str> = f.hits.iter().map(|h| h.key.as_str()).collect();
    let (l, t) = f
        .letters
        .iter()
        .find(|(l, t)| matches!(l, Letter::Single(_)) && matches!(t, Target::Go { win, .. } if !drawn.contains(&win.as_str())))
        .cloned()
        .expect("a lettered agent counted in a `… more`");
    let Letter::Single(c) = l else { unreachable!() };
    let (shown, now) = on_screen(&f);
    let mut nav = Nav::default();
    let mut fx = Fx::default();
    assert!(nav.act(Key::Char(c), &shown, now, &mut fx), "closes and goes");
    assert_eq!(fx.went, [t]);
    // An overflow letter too, `;` + letter.
    if let Some((Letter::Overflow(c), t)) = f.letters.iter().find(|(l, t)| {
        matches!(l, Letter::Overflow(_)) && matches!(t, Target::Go { win, .. } if !drawn.contains(&win.as_str()))
    }) {
        let mut fx = Fx::default();
        let mut nav = Nav::default();
        assert!(nav.handle(&[Key::Char(';'), Key::Char(*c)], &shown, now, &mut fx));
        assert_eq!(fx.went, std::slice::from_ref(t));
    }
    // A letter nobody holds: says so on the header, stays open.
    let free = ('a'..='z').find(|c| !f.letters.iter().any(|(l, _)| *l == Letter::Single(*c)));
    if let Some(c) = free {
        let mut fx = Fx::default();
        let mut nav = Nav::default();
        assert!(!nav.act(Key::Char(c), &shown, now, &mut fx));
        assert!(nav.msg.is_some() && fx.went.is_empty());
    }
}

#[test]
fn a_click_is_enter_and_a_kid_row_is_the_kid() {
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 200, 55);
    let (shown, now) = on_screen(&f);
    let h = hit_of(&f, "@3").clone();
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    // Its bottom-right corner is still the card.
    assert!(nav.act(click(h.x + h.w - 1, h.y + h.h - 1), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@3".into(), session: "main".into() }]);
    // A kid's row, inside its parent's card, is the KID.
    let k = hit_of(&f, "@16").clone();
    let p = hit_of(&f, "@12").clone();
    assert!(p.contains(k.x, k.y) && k.h == 1);
    let mut fx = Fx::default();
    assert!(nav.act(click(k.x + 3, k.y), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@16".into(), session: "tmux".into() }]);
    // The parent's own rows are still the parent.
    let mut fx = Fx::default();
    assert!(nav.act(click(p.x + 3, p.y + 1), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@12".into(), session: "tmux".into() }]);
    // A release, the wheel, and the blank rule do nothing.
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(Key::Mouse(Mouse { button: 0, col: h.x, row: h.y, press: false }), &shown, now, &mut fx));
    assert!(!nav.act(Key::Mouse(Mouse { button: 64, col: h.x, row: h.y, press: true }), &shown, now, &mut fx));
    assert!(!nav.act(click(f.width - 1, 1), &shown, now, &mut fx));
    assert!(fx.went.is_empty());
}

/// Input resolves against the frame ON SCREEN, and a card that only just
/// moved under the pointer takes no press (the sidebar's guard).
#[test]
fn input_goes_by_the_frame_on_screen_and_a_moved_card_waits() {
    let here = ("@4", "main");
    let a = lay(&built_of(families(), here, "all", "spaces"), 200, 55);
    // The same day without @2: @3's card slides up into @2's place.
    let gone = |r: &String| r.split('\x1f').any(|f| f == "@2");
    let b = lay(&built_of(families().into_iter().filter(|r| !gone(r)).collect(), here, "all", "spaces"), 200, 55);
    let (h2, h3) = (hit_of(&a, "@2").clone(), hit_of(&b, "@3").clone());
    assert_eq!((h2.x, h2.y), (h3.x, h3.y), "@3 lands where @2 was");
    let t0 = Instant::now();
    let mut shown = Shown::default();
    shown.show(a.clone(), t0);
    // B laid out but not painted yet: a press still means A's @2.
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(h2.x + 1, h2.y), &shown, t0 + Duration::from_secs(1), &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@2".into(), session: "main".into() }]);
    // B reaches the screen at t1: a press there 100 ms later is ignored...
    let t1 = t0 + Duration::from_secs(1);
    shown.show(b.clone(), t1);
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(click(h3.x + 1, h3.y), &shown, t1 + Duration::from_millis(100), &mut fx));
    assert!(fx.went.is_empty(), "{:?}", fx.went);
    // ...but not once it has sat there the guard's time.
    assert!(nav.act(click(h3.x + 1, h3.y), &shown, t1 + nav::SETTLE + Duration::from_millis(10), &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@3".into(), session: "main".into() }]);
    // A card that stayed put takes a press at once (@11 never moved).
    let h11 = hit_of(&b, "@11").clone();
    assert_eq!((h11.x, h11.y), (hit_of(&a, "@11").x, hit_of(&a, "@11").y));
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(h11.x + 1, h11.y), &shown, t1 + Duration::from_millis(100), &mut fx));
    assert_eq!(fx.went.len(), 1);
}

#[test]
fn the_ways_out_and_the_reserved_slash() {
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 200, 55);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    for keys in [vec![Key::Esc], vec![Key::CtrlC], vec![Key::AltW, Key::Tab]] {
        let mut nav = Nav::default();
        nav.settle(&f, Some("@2"));
        assert!(nav.handle(&keys, &shown, now, &mut fx), "{keys:?} closes");
    }
    // `/`: nothing at all; ⇥ alone steps to the next region.
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    assert!(!nav.act(Key::Char('/'), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("needs:@3"));
    let r0 = hit_of(&f, "needs:@3").region;
    assert!(!nav.act(Key::Tab, &shown, now, &mut fx));
    assert_ne!(hit_of(&f, nav.sel.as_deref().unwrap()).region, r0);
    assert!(!nav.act(Key::BackTab, &shown, now, &mut fx));
    assert_eq!(hit_of(&f, nav.sel.as_deref().unwrap()).region, r0);
    assert!(fx.went.is_empty());
}

#[test]
fn a_failed_jump_says_why_until_the_next_key() {
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 200, 55);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx { fail: Some("pane gone".into()), ..Fx::default() };
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    assert!(!nav.act(Key::Enter, &shown, now, &mut fx), "a failed go stays open");
    assert_eq!(nav.msg.as_deref(), Some("pane gone"));
    let g = ov::layout(&v, 200, 55, &ov::Opts { msg: nav.msg.clone(), ..ov::Opts::default() });
    assert!(ov::plain(&paint(&g, None))[0].contains("✕ pane gone"), "{}", ov::plain(&paint(&g, None))[0]);
    assert!(!nav.act(Key::Down, &shown, now, &mut fx));
    assert_eq!(nav.msg, None, "the next key clears it");
}

#[test]
fn parked_rows_are_reachable() {
    let v = built_of(three(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 200, 55);
    let h = hit_of(&f, "@901").clone();
    assert!(matches!(&h.target, Target::Go { win, .. } if win == "@901"), "{h:?}");
    let (shown, now) = on_screen(&f);
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    let mut fx = Fx::default();
    let mut seen = false;
    for _ in 0..f.titles.len() {
        nav.act(Key::Tab, &shown, now, &mut fx);
        seen |= nav.sel.as_deref() == Some("@901");
    }
    assert!(seen, "⇥ reaches PARKED");
    let mut fx = Fx::default();
    nav.sel = Some("@901".into());
    assert!(nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(fx.went, [h.target]);
}

#[test]
fn the_selection_holds_across_a_redraw_and_falls_back() {
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 200, 55);
    let mut nav = Nav::default();
    nav.sel = Some("@12".into());
    let g = lay(&v, 140, 40);
    nav.settle(&g, Some("@2"));
    assert_eq!(nav.sel.as_deref(), Some("@12"));
    nav.sel = Some("@gone".into());
    nav.settle(&f, Some("@nowhere"));
    assert_eq!(nav.sel.as_deref(), Some("needs:@3"), "no own card: the first asking one (NEEDS YOU's row)");
}

/// A small window: the same boxes, one column, down the ladder; the
/// selection still moves, shows, and goes.
#[test]
fn a_small_window_is_one_column_of_boxes() {
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 60, 30);
    assert!(f.regions.iter().all(|r| r.x == 0 && r.span == 1), "{:?}", f.regions);
    assert!(f.step >= Some(ov::Step::OneLine), "{:?}", f.step);
    check_accounting("families", &v, &f);
    assert!(f.hit("@2").is_some(), "{:?}", f.hits);
    let (shown, now) = on_screen(&f);
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    let mut fx = Fx::default();
    assert!(!nav.act(Key::Down, &shown, now, &mut fx));
    let sel = nav.sel.clone().expect("a selection");
    assert_ne!(sel, "@2");
    // The selection is painted: its row's ground changes.
    let (plain, lifted) = (paint(&f, None), paint(&f, Some(&sel)));
    let h = hit_of(&f, &sel);
    assert_ne!(plain[(h.x, h.y)].bg, lifted[(h.x, h.y)].bg);
    assert!(nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(fx.went.len(), 1);
}

/// The same words and glyphs as the sidebar; the pins' ⌥W key; counts in
/// words; `·` where a letter would be past the pool.
#[test]
fn the_right_side_speaks_the_sidebars_words() {
    for (name, v) in fixtures() {
        let t = ov::plain(&paint(&lay(&v, 200, 55), None)).join("\n");
        assert!(!t.contains('▲'), "{name}: the sidebar's ◉, never ▲\n{t}");
        assert!(!t.contains("1 asks"), "{name}: `1 asking`\n{t}");
    }
    let t = ov::plain(&paint(&lay(&built_of(families(), ("@2", "main"), "all", "spaces"), 200, 55), None)).join("\n");
    assert!(t.contains("◉ s Kua Yu focus timing"), "{t}");
    assert!(t.contains("1 asking"), "{t}");
    assert!(t.contains("⌥W 1 f Class planning"), "{t}");
    let t = ov::plain(&paint(&lay(&built_of(crowd(8, 9), ("@2", "main"), "all", "spaces"), 250, 70), None)).join("\n");
    assert!(t.contains("· sp7 task number"), "{t}");
}

/// The dormancy and stale thresholds are the sidebar's (the feed reads
/// them off its status block into the options); none set: the defaults.
#[test]
fn the_thresholds_are_the_sidebars() {
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    let o = ov::Opts { fold_after: Some(60), stale_after: Some(120), ..ov::Opts::default() };
    let f = ov::layout(&v, 200, 55, &o);
    assert_eq!((f.fold_after, f.stale_after), (60, 120));
    let f = lay(&v, 200, 55);
    assert_eq!((f.fold_after, f.stale_after), (crate::view::FOLD_AFTER_DEFAULT, crate::view::STALE_AFTER_DEFAULT));
}

/// A wide box only for a region one column cannot hold; the crowd keeps
/// PARKED on screen at 200x55.
#[test]
fn regions_span_only_when_they_must() {
    for (name, v) in fixtures() {
        let f = lay(&v, 200, 55);
        for r in &f.regions {
            assert_eq!(r.span, 1, "{name}: {} spans {} at 200x55", r.title, r.span);
        }
    }
    let f = lay(&built_of(crowd(8, 9), ("@2", "main"), "all", "spaces"), 200, 55);
    assert!(f.titles.iter().any(|t| t == "PARKED"), "{:?}", f.titles);
}

/// The reviewer's probe: every size, hits never overlap (but a kid's row
/// inside its card) and never share a key.
#[test]
fn hits_do_not_overlap_or_repeat() {
    let mut bad = Vec::new();
    for (name, v) in fixtures() {
        for (w, h) in [(99u16, 30u16), (100, 29), (101, 31), (143, 40), (300, 12), (100, 200), (100, 30), (199, 54), (101, 30), (145, 31), (190, 30), (500, 40), (102, 100)] {
            let f = lay(&v, w, h);
            check_bounds(&name, &f);
            check_accounting(&name, &v, &f);
            for (i, a) in f.hits.iter().enumerate() {
                for b in &f.hits[i + 1..] {
                    let meet = a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
                    let inside = |o: &ov::Hit, i: &ov::Hit| i.h == 1 && o.x <= i.x && i.x + i.w <= o.x + o.w && o.y < i.y && i.y < o.y + o.h;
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

/// Open to first frame, the overview's own path: the feed from a snapshot
/// (no insight: it never waits for one), the layout, the paint.
#[test]
fn the_first_frame_is_fast() {
    let mut rows = families();
    let mut client = vec![String::new(), "client".into(), CLIENT.into(), "@2".into(), "main".into(), "on".into(), "all".into(), String::new(), String::new()];
    client.extend((0..crate::tmux::STATUS_FORMATS.len()).map(|i| if i == 40 { "spaces".to_string() } else { String::new() }));
    rows.push(client.join("\x1f"));
    let tmux = crate::tmux::Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-ov-none-{}", std::process::id()))));
    let mut best = std::time::Duration::MAX;
    for _ in 0..3 {
        let mut feed = crate::overview::feed::Feed::bare(tmux.clone(), Some(CLIENT.into()), crate::insight::Insights::off());
        feed.core.snapshot = Snapshot::parse(&rows.join("\n"));
        let t = Instant::now();
        let (view, base) = feed.build();
        let f = ov::layout(&view, 200, 55, &base);
        let _ = paint(&f, None);
        best = best.min(t.elapsed());
        assert!(f.hit("@12").is_some());
    }
    eprintln!("overview first frame (families, 200x55, this build): {:.1} ms", best.as_secs_f64() * 1e3);
    assert!(best < std::time::Duration::from_millis(100), "{best:?}");
}

/// NEEDS YOU comes first, in the sidebar's order, a row each that goes to
/// the window the prompt is in; only when someone needs him; yellow-edged,
/// as nothing else on screen is.
#[test]
fn needs_you_comes_first_and_stands_out() {
    for (name, v) in fixtures() {
        let f = lay(&v, 200, 55);
        let first = f.titles.first().map(String::as_str);
        assert_eq!(first == Some("NEEDS YOU"), !v.needs.is_empty(), "{name}: {:?}", f.titles);
        assert_eq!(f.titles.iter().filter(|t| *t == "NEEDS YOU").count(), usize::from(!v.needs.is_empty()), "{name}");
    }
    let v = built_of(families(), ("@2", "main"), "all", "spaces");
    let f = lay(&v, 200, 55);
    // Its rows in view.needs' order (the sidebar's), drawn as hits.
    let rows: Vec<&ov::Hit> = f.hits.iter().filter(|h| h.key.starts_with("needs:")).collect();
    let want: Vec<String> = v.needs.iter().map(|n| format!("needs:{}", n.target().window_id)).collect();
    assert_eq!(rows.iter().map(|h| h.key.clone()).collect::<Vec<_>>(), want);
    assert!(rows.iter().all(|h| h.region == 0 && h.asks));
    let t = ov::plain(&paint(&f, None)).join("\n");
    assert!(t.contains("asks: Which deck?"), "{t}");
    // The selection's fallback is the first asking row; ⏎ goes to its window.
    let (shown, now) = on_screen(&f);
    let mut nav = Nav::default();
    nav.settle(&f, Some("@nowhere"));
    assert_eq!(nav.sel.as_deref(), Some(want[0].as_str()));
    let mut fx = Fx::default();
    assert!(nav.act(Key::Enter, &shown, now, &mut fx));
    let n0 = v.needs[0].target();
    assert_eq!(fx.went, [Target::Go { win: n0.window_id.clone(), session: n0.session.clone() }]);
    // Yellow edges: its box's corner, and no other box's.
    let buf = paint(&f, None);
    let yellow = Ink::Pal("yellow").color();
    let corners: Vec<&ov::Placement> = f.regions.iter().filter(|r| buf[(r.x, r.y)].fg == yellow).collect();
    assert_eq!(corners.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["NEEDS YOU"]);
    // Small and crowded, still first and still there.
    let v = built_of(crowd(8, 9), ("@2", "main"), "all", "spaces");
    for (w, h) in [(60, 30), (100, 30), (200, 55)] {
        let f = lay(&v, w, h);
        assert_eq!(f.titles.first().map(String::as_str), Some("NEEDS YOU"), "{w}x{h}");
        let t = ov::plain(&paint(&f, None)).join("\n");
        assert!(t.contains("NEEDS YOU"), "{w}x{h}\n{t}");
    }
}

/// A wide popup gets more columns, never wider boxes.
#[test]
fn the_width_goes_to_more_columns() {
    let v = built_of(crowd(8, 9), ("@2", "main"), "all", "spaces");
    for w in [120u16, 160, 197, 250, 300] {
        let f = lay(&v, w, 55);
        let mut xs: Vec<u16> = f.regions.iter().map(|r| r.x).collect();
        xs.sort_unstable();
        xs.dedup();
        let cols = (usize::from(w) + 2) / (ov::MIN_COL + 2);
        assert_eq!(xs.len(), cols, "{w}: {:?}", f.regions);
        for r in &f.regions {
            assert!(usize::from(r.w) <= r.span * ov::MAX_COL + (r.span - 1) * 2, "{w}: {r:?}");
        }
    }
}

/// The header's keys are never cut at 120 wide; a small window keeps the
/// way out.
#[test]
fn the_header_hint_fits() {
    for (name, v) in fixtures() {
        let t = ov::plain(&paint(&lay(&v, 120, 32), None))[0].clone();
        assert!(t.contains("a-z select · ⏎ go · ⌥W ⇥ / esc → back to main:1"), "{name}: {t}");
        let t = ov::plain(&paint(&lay(&v, 40, 20), None))[0].clone();
        assert!(t.contains("esc"), "{name}: {t}");
    }
}

/// The coordinator's live day: one space, `main`, its window 0 a plain
/// shell (the client is on it), window 1 an agent asking; a long PARKED.
fn lone() -> Vec<String> {
    let sp = [("space_index", "1"), ("space_color", "#b4befe")];
    let mut rows = vec![
        row("main", 0, "@0", &[("path", "/x/sh"), sp[0], sp[1]]),
        ag("main", 1, "@1", "needs-input", "Asks one", 60, &[("detail_kind", "ask"), ("detail", "Which?"), sp[0], sp[1]]),
    ];
    for k in 1..=8 {
        let id = format!("@{}", 900 + k);
        let label = format!("Parked {k}");
        let ts = k.to_string();
        rows.push(row("stash", k, &id, &[("summary", "x"), ("stash_label", label.as_str()), ("stash_ts", ts.as_str())]));
    }
    rows
}

/// Someone needs him: the overview opens on the first NEEDS YOU row, so ⏎
/// at once goes to the asking window (not the one he is on).
#[test]
fn enter_at_once_goes_to_the_one_who_needs_him() {
    let v = built_of(lone(), ("@0", "main"), "all", "spaces");
    let f = lay(&v, 160, 45);
    assert!(f.hit("@0").is_some(), "his own shell is drawn: {:?}", f.hits);
    let (shown, now) = on_screen(&f);
    let mut nav = Nav::default();
    nav.settle(&f, v.cur_win.as_deref());
    assert_eq!(nav.sel.as_deref(), Some("needs:@1"));
    let mut fx = Fx::default();
    assert!(nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@1".into(), session: "main".into() }]);
    // A go that fails stays open and says why.
    let mut nav = Nav::default();
    nav.settle(&f, v.cur_win.as_deref());
    let mut fx = Fx { fail: Some("no such window".into()), ..Fx::default() };
    assert!(!nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(nav.msg.as_deref(), Some("no such window"));
    // Nobody needs him: his own window.
    let calm: Vec<String> = lone().into_iter().map(|r| r.replace("needs-input", "idle")).collect();
    let v = built_of(calm, ("@0", "main"), "all", "spaces");
    let f = lay(&v, 160, 45);
    let mut nav = Nav::default();
    nav.settle(&f, v.cur_win.as_deref());
    assert_eq!(nav.sel.as_deref(), Some("@0"));
}

/// NEEDS YOU | main | PARKED side by side: → from the NEEDS YOU row is
/// main's card (the box right next to it), → again PARKED's FIRST row.
#[test]
fn right_goes_to_the_next_box_over() {
    let v = built_of(lone(), ("@0", "main"), "all", "spaces");
    let f = lay(&v, 160, 45);
    let xs: Vec<(&str, u16)> = f.regions.iter().map(|r| (r.title.as_str(), r.x)).collect();
    assert_eq!(xs.len(), 3, "{xs:?}");
    assert!(xs[0].0 == "NEEDS YOU" && xs[1].0 == "1 main" && xs[2].0 == "PARKED" && xs[0].1 < xs[1].1 && xs[1].1 < xs[2].1, "{xs:?}");
    let parked = f.hits.iter().position(|h| h.region == 2).expect("parked rows");
    let first_parked = f.hits[parked].clone();
    assert!(f.hits.iter().filter(|h| h.region == 2).all(|h| h.y >= first_parked.y));
    let (shown, now) = on_screen(&f);
    let mut nav = Nav::default();
    nav.settle(&f, v.cur_win.as_deref());
    let mut fx = Fx::default();
    assert!(!nav.act(Key::Char(crate::review::view::RIGHT), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@1"));
    assert!(!nav.act(Key::Char(crate::review::view::RIGHT), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some(first_parked.key.as_str()));
    // And back: ← lands on main's card, then the NEEDS YOU row.
    assert!(!nav.act(Key::Char(crate::review::view::LEFT), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@1"));
    assert!(!nav.act(Key::Char(crate::review::view::LEFT), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("needs:@1"));
    assert!(fx.went.is_empty());
}

/// The frames, for a person to look at (writes the review file).
#[test]
#[ignore]
fn overview_frames_for_review() {
    let out = std::env::var("OVERVIEW_FRAMES").unwrap_or_else(|_| "/private/tmp/claude-501/s/412011989078/scratchpad/unit-o-frames.txt".into());
    let mut s = String::new();
    let sets: Vec<(&str, ViewModel)> = vec![
        ("families, by space", built_of(families(), ("@2", "main"), "all", "spaces")),
        ("three desk tabs, inbox", built_of(three(), ("@2", "main"), "all", "inbox")),
        ("many(14) desk tabs, by space", built_of(many(14), ("@2", "main"), "all", "spaces")),
        ("crowd: 8 more spaces of 9", built_of(crowd(8, 9), ("@2", "main"), "all", "spaces")),
    ];
    for (name, v) in &sets {
        for (w, h) in [(200, 55), (140, 40), (100, 30), (60, 30)] {
            let f = lay(v, w, h);
            let mut nav = Nav::default();
            nav.settle(&f, v.cur_win.as_deref());
            s.push_str(&format!("==== {name} · {w}x{h} · step {:?} · selected {:?}\n", f.step, nav.sel));
            for l in ov::plain(&paint(&f, nav.sel.as_deref())) {
                s.push_str(l.trim_end());
                s.push('\n');
            }
            s.push('\n');
        }
    }
    std::fs::write(&out, s).expect("write the frames");
}
