//! A tab being parked, closed, opened, answered, ... ([`Agent::busy_at`]):
//! its row says the verb, with the spinner, over whatever state it has, in
//! both views and every width mode, and no fold hides it.

use super::inbox::{built_of, inbox_rows, mode, report};
use super::kept::with;
use super::*;
use crate::bands;
use crate::sidebar::layout::Mode;
use crate::view::Verb;

/// `verb` set `ago` seconds before NOW, as a script marks a tab.
fn mark(verb: &str, ago: i64) -> String {
    format!("{verb} {}", NOW - ago)
}

/// The inbox fixture with `@tab_busy` set on `wins`.
fn marked_view(wins: &[&str], verb: &str, opt: &str) -> ViewModel {
    let m = mark(verb, 1);
    let set: Vec<(&str, &str, &str)> = wins.iter().map(|w| (*w, "tab_busy", m.as_str())).collect();
    built_of(with(&inbox_rows(), &set), ("@2", "main"), "all", opt)
}

/// The first row a click on which goes to `win`.
fn row_of<'a>(f: &'a Frame, win: &str) -> &'a Row {
    let is = |t: &Target| matches!(t, Target::Go { win: w, .. } | Target::Shell { win: w, .. } if w == win);
    f.rows.iter().find(|r| r.targets.iter().any(|(_, _, t)| is(t))).unwrap_or_else(|| panic!("{win} not in {:#?}", texts(f)))
}

const VIEWS: [&str; 2] = ["inbox", ""];

/// Working (@11), asking (@3, its NEEDS YOU card), idle (@14), a pin (@5)
/// and a shell (@6): all say `⠋ parking…` in lavender and animate; no %, no
/// state word left.
#[test]
fn every_kind_of_row_says_its_verb() {
    for opt in VIEWS {
        let wins = ["@11", "@3", "@14", "@5", "@6"];
        let v = marked_view(&wins, "parking", opt);
        let f = layout(&v, 42, 70, &Opts::default());
        let word = bold(format!("{} parking…", SPIN[0]), BUSY_HUE);
        for w in wins {
            let r = row_of(&f, w);
            assert!(r.segs.contains(&word) && r.anim, "{opt:?} {w}: {:?}", r.text());
            assert!(!r.text().contains('%') && !r.text().contains("working") && !r.text().contains("asks"), "{:?}", r.text());
        }
        assert!(f.spin);
        // Not yet, or not any more: the state is back.
        let calm = layout(&marked_view(&[], "parking", opt), 42, 70, &Opts::default());
        let late = layout(&v, 42, 70, &Opts { now: Some((NOW + crate::view::BUSY_TTL) as f64), ..Opts::default() });
        assert!(![&calm, &late].iter().any(|f| f.rows.iter().any(|r| r.text().contains("parking…"))), "{opt:?}");
        // The same rows, in the same places.
        assert_eq!(f.rows.len(), calm.rows.len());
        for w in wins {
            let at = |f: &Frame| f.rows.iter().position(|r| std::ptr::eq(r, row_of(f, w)));
            assert_eq!(at(&f), at(&calm), "{opt:?} {w} moved");
        }
    }
}

/// Compact and the rail: the cap pulses lavender (solid one second, the bare
/// letter the next), no spinner glyph; compact says the verb for the title.
#[test]
fn the_narrow_modes_pulse_the_cap() {
    for opt in VIEWS {
        for (m, w) in [(Mode::Compact, 14u16), (Mode::Rail, 6)] {
            let wins = ["@11", "@3", "@14", "@5", "@6"];
            let v = marked_view(&wins, "closing", opt);
            let calm = layout(&marked_view(&[], "closing", opt), w, 60, &mode(m));
            let at = |now: i64| layout(&v, w, 60, &Opts { now: Some(now as f64), ..mode(m) });
            let (on, off) = (at(NOW), at(NOW + 1));
            assert_eq!(on.rows.len(), calm.rows.len());
            for win in wins {
                let (a, b) = (row_of(&on, win), row_of(&off, win));
                let solid = |r: &Row| r.segs.iter().any(|s| s.bg == Some(Ink::Pal(BUSY_HUE)));
                assert!(a.anim && solid(a) && !solid(b), "{opt:?} {m:?} {win}: {:?}", a.text());
                if m == Mode::Compact && win != "@6" {
                    assert!(a.text().contains("closing…"), "{opt:?} {win}: {:?}", a.text());
                }
            }
            assert!(on.spin && !on.rows.iter().any(|r| SPIN.iter().any(|g| r.text().contains(g))));
        }
    }
}

/// In every mode, marking a tab busy moves nothing. Every row goes to
/// what it went to, one tab at a time and at every height: a working card
/// with a % (@12), an asking one with its last % (@3), each kind besides.
/// The rail's number row stays, blank.
#[test]
fn a_busy_card_moves_no_row() {
    let rows = with(&inbox_rows(), &[("@3", "progress", report(40, 60).as_str())]);
    let mut numbers = 0;
    for opt in VIEWS {
        for (m, w) in [(Mode::Full, 42u16), (Mode::Compact, 14), (Mode::Compact, 20), (Mode::Rail, 6), (Mode::Rail, 4)] {
            for win in ["@11", "@12", "@3", "@5", "@6"] {
                let build = |rows: &[String]| built_of(rows.to_vec(), ("@2", "main"), "all", opt);
                let (calm, busy) = (build(&rows), build(&with(&rows, &[(win, "tab_busy", mark("closing", 1).as_str())])));
                for h in [16u16, 24, 34, 46, 60] {
                    let (a, b) = (layout(&calm, w, h, &mode(m)), layout(&busy, w, h, &mode(m)));
                    // (Each row's targets in order: a word may shift its
                    // neighbours on a shared line of shells.)
                    let row = |r: &Row| {
                        let mut t: Vec<Option<Target>> = (0..w).map(|x| r.target_at(x).cloned()).collect();
                        t.dedup();
                        t
                    };
                    let targets = |f: &Frame| f.rows.iter().map(row).collect::<Vec<_>>();
                    assert!(targets(&a) == targets(&b), "{opt:?} {m:?} {w}x{h} {win}\n{:#?}\n{:#?}", texts(&a), texts(&b));
                    if m == Mode::Rail {
                        let digits = |f: &Frame| {
                            f.rows.iter().filter(|r| matches!(r.target_at(2), Some(Target::Go { win: x, .. }) if x == win)).filter(|r| r.text().contains(char::is_numeric)).count()
                        };
                        numbers += digits(&a);
                        assert!(digits(&b) == 0 || win == "@5", "{opt:?} {w}x{h} {win}: {:#?}", texts(&b));
                    }
                }
            }
        }
    }
    assert!(numbers > 0, "no rail number ever shown: the test proves nothing");
}

/// At every height the idle folds (`N idle ·`, `+N more ·`, compact's `○` row
/// of caps) hold the other idle agents, never a busy one; a dormant space
/// with one is open.
#[test]
fn a_busy_tab_is_never_folded() {
    let is_fold = |r: &Row| {
        let t = r.text();
        r.covers.len() > 1 && (t.contains("idle ·") || t.contains("more ·") || t.trim_start().starts_with('○'))
    };
    for opt in VIEWS {
        for (m, w) in [(Mode::Full, 42u16), (Mode::Compact, 14)] {
            let mut folds = 0;
            for h in 14..50u16 {
                for id in ["@4", "@14", "@22"] {
                    let f = layout(&marked_view(&[id], "opening", opt), w, h, &mode(m));
                    for r in f.rows.iter().filter(|r| is_fold(r)) {
                        folds += 1;
                        assert!(!r.covers.iter().any(|c| c.1 == id), "{opt:?} {m:?} {h} {id}: {:?}", r.text());
                    }
                }
            }
            assert!(folds > 0, "{opt:?} {m:?}: nothing ever folded");
        }
    }
    let v = marked_view(&["@21"], "opening", "");
    let o = bands::BandOpts::of(&v);
    let sp = |v: &ViewModel| v.spaces.iter().find(|s| s.name == "school").cloned().unwrap();
    let old = |mut s: crate::view::Space| {
        s.thread_at = Some(NOW - 30 * 86_400);
        s
    };
    assert!(!bands::dormant(&old(sp(&v)), o));
    assert!(bands::dormant(&old(sp(&marked_view(&[], "opening", ""))), o));
}

/// A perm card being answered: no chip left to click twice, the verb for its
/// state; the sidebar's own mark, so no option is read for it.
#[test]
fn an_answered_card_has_no_chips() {
    let mut v = view(vec![a("main", 1, "needs-input", "Fix it").with("detail_kind", "perm").with("detail", "Bash ls")], None);
    let chips = |f: &Frame| f.rows.iter().flat_map(|r| &r.targets).filter(|(_, _, t)| matches!(t, Target::Answer { .. })).count();
    let before = layout(&v, 50, 40, &Opts::default());
    assert_eq!(chips(&before), 2);
    v.needs[0].agent.local = Some(Verb::Allowing);
    let f = layout(&v, 50, 40, &Opts::default());
    assert_eq!((chips(&f), f.needs.clone()), (0, before.needs.clone()));
    assert!(f.rows[f.needs.start + 1].text().contains("allowing…"), "{:#?}", texts(&f));
}

/// Children: a row and a strip's pill say it too, and a desk row (its glyph
/// alone).
#[test]
fn kids_and_desk_rows_say_it() {
    let m = mark("closing", 1);
    let v = view(
        vec![
            a("main", 1, "running", "Parent"),
            a("main", 2, "idle", "Kid one").with("child", "@1").with("tab_busy", &m),
            a("main", 3, "idle", "Kid two").with("child", "@1"),
            a("main", 4, "idle", "A question").with("path", &format!("{}/desk", std::env::var("HOME").unwrap())).with("tab_busy", &m),
        ],
        None,
    );
    let o = Opts { kids_open: vec!["@1".into()], ..Opts::default() };
    let f = layout(&v, 42, 40, &o);
    let kid = f.rows.iter().find(|r| r.text().contains("Kid one")).unwrap();
    assert!(kid.text().contains("closing…") && kid.anim, "{:?}", kid.text());
    let cx = Cx { w: 42, b: Badge::of(&v, &Bar::default()), now: v.now, spin: 0, home: None, cur: None, shells: true, resumes: false, stale_after: crate::view::STALE_AFTER_DEFAULT, fold_after: crate::view::FOLD_AFTER_DEFAULT, open: &o.kids_open, kids: KidForm::Strip, kept: KeptForm::No, wrap: false, would_wrap: None };
    let split = v.kids_split();
    let parent = split.agents().find(|a| a.window_id == "@1").unwrap();
    let strip = kid_strip(parent, cx, Ink::Canvas, seg(" ", "text"), false, "overlay2");
    assert!(strip.text().contains("closing…") && strip.anim, "{:?}", strip.text());
    let desk = row_of(&f, "@4");
    assert!(desk.segs.contains(&bold(SPIN[0], BUSY_HUE)) && desk.anim && !desk.text().contains("closing"), "{:?}", desk.text());
}

/// Narrow, long names: every frame still exactly its size, every agent
/// accounted for.
#[test]
fn busy_rows_fit_every_width() {
    for opt in VIEWS {
        let v = marked_view(&["@11", "@3", "@14", "@5", "@6", "@2"], "snoozing", opt);
        for w in [10u16, 16, 20, 24, 26, 30, 34, 60] {
            let f = layout(&v, w, 50, &Opts::default());
            assert!(texts(&f).iter().all(|l| dwidth(l) == usize::from(w)), "{w}: {:#?}", texts(&f));
        }
        for (m, w) in [(Mode::Compact, 12u16), (Mode::Compact, 14), (Mode::Rail, 4), (Mode::Rail, 6)] {
            let f = layout(&v, w, 50, &mode(m));
            assert!(texts(&f).iter().all(|l| dwidth(l) == usize::from(w)), "{w}: {:#?}", texts(&f));
        }
    }
}

/// A pressed row is lifted whole (its card's touching rows), a chip
/// inverted; nothing else of the frame changes.
#[test]
fn a_press_lifts_its_target_alone() {
    let v = marked_view(&[], "parking", "inbox");
    let f = layout(&v, 42, 60, &Opts::default());
    let mut plain = Buffer::empty(Rect::new(0, 0, 42, 60));
    paint(&f, &mut plain);
    let t = Target::Go { win: "@11".into(), session: "tmux".into() };
    let ys: Vec<u16> = (0..60u16).filter(|&y| f.rows[usize::from(y)].target_at(8) == Some(&t)).collect();
    assert_eq!(ys.len(), 2, "a two-row card");
    let mut b = plain.clone();
    press(&f, &mut b, &t, ys[1]);
    for y in 0..60u16 {
        assert_eq!((0..42u16).any(|x| b[(x, y)] != plain[(x, y)]), ys.contains(&y), "row {y}");
    }
    assert_eq!(b[(8, ys[0])].bg, crate::palette::color("surface2"));
    // A chip (the dock's, the header's hint): its own cells, swapped.
    let y = (0..60u16).find(|&y| f.rows[usize::from(y)].targets.iter().any(|(_, _, t)| *t == Target::View)).expect("the view hint");
    let mut b = plain.clone();
    press(&f, &mut b, &Target::View, y);
    for x in 0..42u16 {
        let (p, q) = (&plain[(x, y)], &b[(x, y)]);
        let on = f.target(x, y) == Some(&Target::View);
        assert_eq!((q.fg, q.bg), if on { (p.bg, p.fg) } else { (p.fg, p.bg) }, "{x}");
    }
}
