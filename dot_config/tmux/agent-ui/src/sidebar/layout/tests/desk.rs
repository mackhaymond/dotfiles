//! THE DESK (`super::super::desk`, [`crate::bands::Band::Desk`]): desk tabs
//! (main, cwd `~/desk`) in their own section in both views and every mode,
//! out of WORKING, OPEN and main's group and counts; NEEDS YOU and PINNED
//! win; DESK folds first; everyone on screen exactly once at every size; no
//! desk tab, no change.

use super::inbox::{ag, built_of, fits, got, inbox_rows, mode, report, row_of, want};
use super::*;
use crate::bands::{self, BandOpts, Kind as BK, View};
use crate::sidebar::layout::Mode;
use crate::view::{desk_root, id_num, in_desk, DESK_SPACE};
use std::collections::BTreeMap;

const MAIN: [(&str, &str); 2] = [("space_index", "1"), ("space_color", "#b4befe")];

/// `~/desk/<sub>` (`~/desk` itself for "").
fn desk_dir(sub: &str) -> String {
    let r = desk_root().expect("a $HOME");
    if sub.is_empty() { r.to_string() } else { format!("{r}/{sub}") }
}

/// A desk tab: main at index `i`, its pane in `~/desk/<i>`.
fn desk(i: u32, id: &str, st: &str, title: &str, ago: i64, more: &[(&str, &str)]) -> String {
    let path = desk_dir(&format!("2026-12-05-t{i}"));
    let mut set: Vec<(&str, &str)> = vec![("path", path.as_str()), MAIN[0], MAIN[1]];
    set.extend_from_slice(more);
    ag("main", i, id, st, title, ago, &set)
}

/// The inbox fixture ([`inbox_rows`]: 3 working, 5 open, 1 asking, 1 pinned,
/// 2 shells over 3 spaces) and THREE desk tabs: @40 working at 40%, @41
/// idle 12m, @42 idle 3h.
pub(super) fn three() -> Vec<String> {
    let r40 = report(40, 20);
    let mut rows = inbox_rows();
    rows.extend([
        desk(10, "@40", "running", "scooter under $800", 300, &[("progress", &r40)]),
        desk(11, "@41", "idle", "in-unit laundry", 12 * 60, &[]),
        desk(12, "@42", "idle", "why is laptop slow", 3 * 3600, &[]),
    ]);
    rows
}

/// The inbox fixture and `n` desk tabs @50.. across states (working with a
/// report and without, idle new and old, asking, done unseen, pinned...);
/// from 5, a child @99 of @50 (a desk tab's kid, in `~/desk` too).
pub(super) fn many(n: usize) -> Vec<String> {
    let mut rows = inbox_rows();
    for k in 0..n {
        let (i, id) = (20 + k as u32, format!("@{}", 50 + k));
        let r = |p: u8, ago: i64| report(p, ago);
        let row = match k % 12 {
            0 => desk(i, &id, "running", "scooter under $800", 300, &[("progress", &r(55, 30))]),
            1 => desk(i, &id, "running", "no report yet", 400, &[]),
            2 => desk(i, &id, "idle", "in-unit laundry", 600, &[]),
            3 => desk(i, &id, "idle", "why is laptop slow", 3 * 3600, &[]),
            4 => desk(i, &id, "needs-input", "desk asks", 90, &[("detail_kind", "ask"), ("detail", "Which one?")]),
            5 => desk(i, &id, "done", "desk done", 60, &[("detail_kind", "done"), ("detail", "found 3")]),
            6 => desk(i, &id, "idle", "two days old", 2 * 86_400, &[]),
            7 => desk(i, &id, "running", "fresh ten", 120, &[("progress", &r(10, 10))]),
            8 => desk(i, &id, "idle", "kept desk thing", 3600, &[("pinned", "200")]),
            9 => desk(i, &id, "idle", "an hour", 3600, &[]),
            10 => desk(i, &id, "idle", "five minutes", 300, &[]),
            _ => desk(i, &id, "running", "nearly done", 200, &[("progress", &r(90, 5))]),
        };
        rows.push(row);
    }
    if n >= 5 {
        let path = desk_dir("2026-12-05-t20");
        rows.push(ag("main", 40, "@99", "running", "kid task", 100, &[("child", "@50"), ("path", &path), MAIN[0], MAIN[1]]));
    }
    rows
}

/// `rows` built with the client on `here`, every space shown, `opt` the view.
fn of(rows: Vec<String>, here: (&str, &str), opt: &str) -> ViewModel {
    built_of(rows, here, "all", opt)
}

/// As a renderer prepares it: kids folded, pins split, desk split.
fn prepared(v: &ViewModel) -> ViewModel {
    let v = if v.has_kids() { v.kids_split() } else { v.clone() };
    let v = if v.agents().any(|a| a.is_pinned()) { v.pins_split() } else { v };
    if v.has_desk() { v.desk_split() } else { v }
}

/// What the by-space Full view must show once: every agent of every space
/// (the asking ones at their card, an asking desk tab at its NEEDS YOU card).
fn want_spaces(v: &ViewModel) -> BTreeMap<String, usize> {
    groups(v).iter().flat_map(|s| s.agents.iter()).map(|a| (a.window_id.clone(), 1)).collect()
}

/// The rows that stand for `win` alone (its kids aside), not a fold or a
/// count line: it has a row of its own.
fn shown(f: &Frame, win: &str) -> bool {
    f.rows.iter().any(|r| r.covers.first().is_some_and(|c| c.1 == win) && !r.text().contains(" more") && !r.text().contains(" agents"))
}

fn ids(cs: &[&bands::Card]) -> Vec<String> {
    cs.iter().map(|c| c.agent.window_id.clone()).collect()
}

/// The predicate: `~/desk` or under it, compared as text; `~/desktop` is
/// not; only in main, never pinned, a home, a child or a shell.
#[test]
fn the_desk_predicate() {
    let r = desk_dir("");
    assert!(in_desk(&r, &r) && in_desk(&format!("{r}/"), &r) && in_desk(&format!("{r}/a/b"), &r));
    assert!(!in_desk(&format!("{r}top"), &r) && !in_desk("/elsewhere/desk", &r) && !in_desk("", &r));
    assert_eq!(DESK_SPACE, "main");
    let v = of(many(12), ("@2", "main"), "inbox");
    let a = |id: &str| v.spaces.iter().flat_map(|s| s.agents.iter()).find(|a| a.window_id == id).unwrap();
    assert!(a("@50").is_desk() && a("@54").is_desk() && a("@55").is_desk());
    assert!(!a("@58").is_desk(), "pinned: a pin");
    assert!(!a("@99").is_desk(), "a child folds under its parent");
    assert!(!a("@2").is_desk() && !a("@11").is_desk(), "no desk path");
    // Elsewhere: a tab at ~/desk in tmux, a main one at ~/desktop.
    let path = desk_dir("x");
    let top = format!("{}top", desk_dir(""));
    let mut rows = inbox_rows();
    rows.push(ag("tmux", 9, "@70", "idle", "tmux at desk", 60, &[("path", &path)]));
    rows.push(ag("main", 9, "@71", "idle", "main at desktop", 60, &[("path", &top), MAIN[0], MAIN[1]]));
    let v = of(rows, ("@2", "main"), "inbox");
    assert!(!v.has_desk());
}

/// No desk tab, no change: a fixture whose tabs sit at `~/desk` but are not
/// desk tabs (another space; main at `~/desktop`) draws exactly what the
/// same tabs draw elsewhere, every mode, both views, row for row.
#[test]
fn no_desk_tab_draws_what_it_drew() {
    let with = |a: &str, b: &str| {
        let mut rows = inbox_rows();
        rows.push(ag("tmux", 9, "@70", "idle", "tmux at desk", 60, &[("path", a)]));
        rows.push(ag("main", 9, "@71", "running", "main at desktop", 60, &[("path", b), MAIN[0], MAIN[1]]));
        rows
    };
    let top = format!("{}top", desk_dir(""));
    let frame = |f: &Frame| f.rows.iter().map(|r| (r.segs.clone(), r.bg, r.targets.clone(), r.covers.clone())).collect::<Vec<_>>();
    for opt in ["inbox", ""] {
        let a = of(with(&desk_dir("x"), &top), ("@2", "main"), opt);
        let b = of(with("/x/a", "/x/b"), ("@2", "main"), opt);
        for (m, w, h) in [(Mode::Full, 44u16, 60u16), (Mode::Full, 44, 16), (Mode::Full, 30, 24), (Mode::Compact, 14, 40), (Mode::Rail, 4, 40)] {
            assert_eq!(frame(&layout(&a, w, h, &mode(m))), frame(&layout(&b, w, h, &mode(m))), "{opt:?} {m:?} {w}x{h}");
        }
    }
}

/// The bands: DESK in both views (after PINNED in Spaces, after NEEDS YOU
/// in the Inbox), in window order; an asking or freshly done desk tab in
/// NEEDS YOU only, a pinned one in PINNED only, a child under its parent;
/// WORKING and OPEN hold none; the accounting holds, every scope.
#[test]
fn the_bands_place_desk_tabs() {
    for n in [0usize, 1, 5, 12] {
        for scope in ["space", "active", "all"] {
            let v = prepared(&built_of(many(n), ("@2", "main"), scope, "inbox"));
            for view in [View::Inbox, View::Spaces] {
                let ctx = format!("{n} {scope} {view:?}");
                let bs = bands::bands(&v, view, BandOpts::of(&v));
                bands::accounting(&v, view, &bs).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                let desk = ids(&bands::cards_of(&bs, BK::Desk));
                let all = ["@50", "@51", "@52", "@53", "@56", "@57", "@59", "@60", "@61"];
                let want: Vec<String> = all.iter().filter(|x| id_num(x) < 50 + n as u64).map(|x| x.to_string()).collect();
                assert_eq!(desk, want, "{ctx}: window order, no asker, no pin");
                for k in [BK::Working, BK::Open, BK::Space] {
                    for c in bands::cards_of(&bs, k) {
                        assert!(!c.agent.is_desk() && id_num(&c.agent.window_id) < 50 || c.agent.window_id == "@58", "{ctx}: {k:?} {}", c.agent.window_id);
                    }
                }
                if n >= 9 {
                    assert!(ids(&bands::cards_of(&bs, BK::Pins)).contains(&"@58".to_string()), "{ctx}");
                }
                if n >= 5 {
                    let p = v.desk.iter().find(|a| a.window_id == "@50").unwrap();
                    assert_eq!(p.nested.iter().map(|k| k.window_id.as_str()).collect::<Vec<_>>(), ["@99"], "{ctx}");
                    assert!(v.needs.iter().any(|x| x.agent.window_id == "@54"), "{ctx}");
                    assert!(n < 6 || v.needs.iter().any(|x| x.agent.window_id == "@55"), "{ctx}");
                }
            }
        }
    }
}

/// Main's group no longer lists or counts its desk tabs: its counts are
/// the space's less theirs. (A pinned one is a pin: its space still counts
/// it, as every pin's does; so none here.)
#[test]
fn main_no_longer_counts_its_desk() {
    let base = prepared(&of(inbox_rows(), ("@2", "main"), ""));
    let rows: Vec<String> = many(12).into_iter().filter(|r| !r.contains("kept desk thing")).collect();
    let v = prepared(&of(rows, ("@2", "main"), ""));
    let main = |v: &ViewModel| v.spaces.iter().find(|s| s.name == "main").unwrap().clone();
    assert_eq!(main(&v).counts, main(&base).counts);
    assert_eq!(main(&v).agents.iter().map(|a| a.window_id.clone()).collect::<Vec<_>>(), main(&base).agents.iter().map(|a| a.window_id.clone()).collect::<Vec<_>>());
    // And the header says so: main's row is the same with or without them.
    let (f, g) = (layout(&v, 44, 80, &Opts::default()), layout(&base, 44, 80, &Opts::default()));
    assert_eq!(texts(&f)[head(&f, "main")], texts(&g)[head(&g, "main")]);
}

/// A desk tab with a second copy linked into the scoped space counts there
/// as in main: once, and not at all (DESK holds it): the scoped title's
/// counts are the same with or without the link.
#[test]
fn a_linked_desk_tab_leaves_the_scoped_counts() {
    let path = desk_dir("2026-12-05-t11");
    let link = ag("tmux", 9, "@41", "idle", "in-unit laundry", 12 * 60, &[("path", &path), ("space_index", "2"), ("space_color", "#94e2d5")]);
    let base = prepared(&built_of(three(), ("@11", "tmux"), "space", ""));
    let mut rows = three();
    rows.push(link);
    let linked = built_of(rows, ("@11", "tmux"), "space", "");
    // (Before the split the scoped space counts the linked copy.)
    assert_eq!(linked.scope.counts.get(Cat::Idle), base.scope.counts.get(Cat::Idle) + 1);
    let linked = prepared(&linked);
    assert_eq!(linked.scope.session.as_deref(), Some("tmux"));
    assert_eq!(linked.scope.counts, base.scope.counts);
    assert_eq!(linked.counts, base.counts);
}

/// The inbox, Full 44x60: NEEDS YOU, PINNED, DESK, then INBOX/WORKING and
/// OPEN; DESK's header `⌥W / new  3`; one row each: working its glyph and
/// %, idle its age, no space tag; WORKING's and OPEN's headers as without
/// them.
#[test]
fn full_inbox_draws_desk_before_the_inbox() {
    let v = of(three(), ("@2", "main"), "inbox");
    let f = layout(&v, 44, 60, &Opts::default());
    let t = texts(&f);
    let at = |s: &str| find(&f, s);
    let d = at(" DESK");
    assert!(at("NEEDS YOU") < d && at("PINNED") < d && d < at(" INBOX") && at(" INBOX") < at("WORKING"), "{t:#?}");
    assert!(t[d].trim_end().ends_with("⌥W / new  3"), "{:?}", t[d]);
    assert!(f.rows[d].segs.contains(&bold("⌥W /", "blue")), "{:?}", f.rows[d].segs);
    let (y40, y41, y42) = (row_of(&f, "@40").0, row_of(&f, "@41").0, row_of(&f, "@42").0);
    assert_eq!((y40, y41, y42), (d + 1, d + 2, d + 3), "one row each, window order: {t:#?}");
    assert!(t[y40].trim_end().ends_with("40%") && !t[y40].contains("working") && !t[y40].contains("5m"), "{:?}", t[y40]);
    assert!(SPIN.iter().any(|s| t[y40].contains(s)), "{:?}", t[y40]);
    assert!(t[y41].trim_end().ends_with("12m") && t[y42].trim_end().ends_with("3h"), "{:?} {:?}", t[y41], t[y42]);
    assert!(!t[y41].contains("main"), "no space tag: {:?}", t[y41]);
    // Clicks go to the tab, as any card's.
    for x in [2u16, 20, 40] {
        assert!(matches!(f.rows[y41].target_at(x), Some(Target::Go { win, .. }) if win == "@41"));
    }
    // WORKING's and OPEN's headers count no desk tab.
    let base = layout(&of(inbox_rows(), ("@2", "main"), "inbox"), 44, 60, &Opts::default());
    let line = |f: &Frame, s: &str| texts(f)[find(f, s)].clone();
    assert_eq!(line(&f, "WORKING"), line(&base, "WORKING"));
    assert_eq!(line(&f, " OPEN"), line(&base, " OPEN"));
    assert_eq!(got(&f), want(&v), "{t:#?}");
}

/// A silent desk tab (working, no report) says `?%` on its row and is not
/// in WORKING's `?N`.
#[test]
fn a_silent_desk_tab_is_not_workings() {
    let v = of(many(2), ("@2", "main"), "inbox");
    let f = layout(&v, 44, 60, &Opts::default());
    let t = texts(&f);
    assert!(t[row_of(&f, "@51").0].trim_end().ends_with("?%"), "{t:#?}");
    let base = layout(&of(inbox_rows(), ("@2", "main"), "inbox"), 44, 60, &Opts::default());
    assert_eq!(t[find(&f, "WORKING")], texts(&base)[find(&base, "WORKING")]);
    assert!(t[find(&f, "WORKING")].contains("?1"), "{t:#?}");
}

/// By space, Full: DESK is the first group under AGENTS (above main's,
/// the client's), a gap under it; main's group lists no desk tab.
#[test]
fn full_spaces_puts_desk_first() {
    let v = of(three(), ("@2", "main"), "");
    let f = layout(&v, 44, 60, &Opts::default());
    let t = texts(&f);
    let (a, d, m) = (find(&f, " AGENTS"), find(&f, " DESK"), head(&f, "main"));
    assert!(a < d && d < m, "{t:#?}");
    assert_eq!([row_of(&f, "@40").0, row_of(&f, "@41").0, row_of(&f, "@42").0], [d + 1, d + 2, d + 3], "{t:#?}");
    assert!(t[m - 1].trim().is_empty(), "a gap above main: {t:#?}");
    let tmux = head(&f, "tmux");
    for y in m..tmux {
        assert!(!f.rows[y].covers.iter().any(|c| ["@40", "@41", "@42"].contains(&c.1.as_str())), "{t:#?}");
    }
    assert_eq!(got(&f), want_spaces(&v), "{t:#?}");
    // In this space's scope too (DESK is global, as PINNED is).
    let s = built_of(three(), ("@11", "tmux"), "space", "");
    let f = layout(&s, 44, 60, &Opts::default());
    assert!(find(&f, " DESK") < head(&f, "tmux"), "{:#?}", texts(&f));
}

/// NEEDS YOU wins (both views): an asking and a freshly done desk tab are
/// on their NEEDS YOU card, and no DESK row; PINNED wins: a pinned one is
/// in PINNED only.
#[test]
fn needs_you_and_pinned_win() {
    for opt in ["inbox", ""] {
        let v = of(many(12), ("@2", "main"), opt);
        let f = layout(&v, 44, 90, &Opts::default());
        let t = texts(&f);
        for id in ["@54", "@55"] {
            let ys: Vec<usize> = (0..f.rows.len()).filter(|&y| f.rows[y].covers.iter().any(|c| c.1 == id)).collect();
            assert_eq!(ys.len(), 1, "{opt:?} {id}: {t:#?}");
            assert!(f.needs.contains(&ys[0]), "{opt:?} {id} in NEEDS YOU: {t:#?}");
        }
        let (y, r) = row_of(&f, "@58");
        assert!(r.pinned && y < find(&f, " DESK"), "{opt:?}: {t:#?}");
    }
}

/// Every size, Full, both views, 1 to 12 desk tabs: exactly its size,
/// everyone exactly once; the steps only go up; DESK folds first: while
/// any OPEN card or WORKING card has lost its row, every desk tab that can
/// fold has; the client's own never folds; a kid is on its parent's row.
#[test]
fn full_every_size_fits_and_desk_folds_first() {
    let fixtures = [("three", three(), ("@2", "main")), ("five", many(5), ("@2", "main")), ("twelve", many(12), ("@2", "main")),
        ("own", many(12), ("@50", "main"))];
    for (name, rows, here) in fixtures {
        for opt in ["inbox", ""] {
            let v = of(rows.clone(), here, opt);
            let want = if opt == "inbox" { want(&v) } else { want_spaces(&v) };
            let desk: Vec<String> = prepared(&v).desk.iter().filter(|a| a.need_free(&v)).map(|a| a.window_id.clone()).collect();
            let own = here.0;
            for w in [26u16, 34, 44, 60] {
                let mut last = 0;
                for h in (3..=70u16).rev() {
                    let f = layout(&v, w, h, &Opts::default());
                    let ctx = format!("{name} {opt:?} {w}x{h} step {}", f.agents_step);
                    fits(&f, w, h, &ctx);
                    assert_eq!(got(&f), want, "{ctx}: {:#?}", texts(&f));
                    assert!(f.agents_step >= last, "{ctx}");
                    last = f.agents_step;
                    // The kid rides on its parent's row.
                    if let Some(r) = f.rows.iter().find(|r| r.covers.iter().any(|c| c.1 == "@99")) {
                        assert!(r.covers.iter().any(|c| c.1 == "@50"), "{ctx}: {:#?}", texts(&f));
                    }
                    // The client's own desk tab: never in a fold line.
                    if desk.iter().any(|d| d == own) {
                        let r = f.rows.iter().find(|r| r.covers.iter().any(|c| c.1 == own)).unwrap();
                        assert!(!r.text().contains("+") || r.covers.len() <= 2, "{ctx}: {:#?}", texts(&f));
                    }
                    if opt == "inbox" {
                        let lost = ["@4", "@13", "@14", "@21", "@22", "@2", "@11", "@12"].iter().any(|x| !shown(&f, x));
                        let foldable: Vec<&String> = desk.iter().filter(|d| d.as_str() != own).collect();
                        if lost && foldable.len() >= 2 {
                            assert!(foldable.iter().all(|d| !shown(&f, d)), "{ctx}: DESK folds first {:#?}", texts(&f));
                        }
                    }
                }
            }
        }
    }
}

impl Agent {
    /// (Test) not asking on its own NEEDS YOU entry in `v`.
    fn need_free(&self, v: &ViewModel) -> bool {
        !v.needs.iter().any(|n| n.via.is_none() && n.agent.window_id == self.window_id)
    }
}

/// Compact and Rail, both views, every height: exactly their size, nobody
/// twice; tall, everyone once; compact's ` desk` label in place (after
/// PINNED, before ` working` / the first space).
#[test]
fn compact_and_rail_have_a_desk() {
    for (name, rows) in [("three", three()), ("twelve", many(12))] {
        for opt in ["inbox", ""] {
            let v = of(rows.clone(), ("@2", "main"), opt);
            let want = want(&v);
            for (m, w) in [(Mode::Compact, 14u16), (Mode::Compact, 20), (Mode::Rail, 4)] {
                for h in (1..=60u16).rev() {
                    let f = layout(&v, w, h, &mode(m));
                    let ctx = format!("{name} {opt:?} {m:?} {w}x{h}");
                    fits(&f, w, h, &ctx);
                    let g = got(&f);
                    assert!(g.values().all(|&n| n == 1), "{ctx}: {g:?} {:#?}", texts(&f));
                    if h >= 56 {
                        // (Agents: the shells' rows are each renderer's own business.)
                        let agents = |m: &BTreeMap<String, usize>| m.iter().filter(|(k, _)| !["@6", "@15"].contains(&k.as_str())).map(|(k, v)| (k.clone(), *v)).collect::<BTreeMap<_, _>>();
                        assert_eq!(agents(&g), agents(&want), "{ctx}: {:#?}", texts(&f));
                    }
                }
                if m == Mode::Compact {
                    let f = layout(&v, w, 60, &mode(m));
                    let t = texts(&f);
                    let y = |s: &str| t.iter().position(|l| l.trim_end() == s).unwrap_or_else(|| panic!("{s:?} {t:#?}"));
                    let next = if opt == "inbox" { y(" working") } else { t.iter().position(|l| l.contains("main") && !l.contains("desk")).unwrap() };
                    assert!(y(" pinned") < y(" desk") && y(" desk") < next, "{name} {opt:?}: {t:#?}");
                }
            }
        }
    }
}

/// Short of rows, compact: DESK's rows give way first (fold, then cut),
/// before WORKING's; the client's own desk tab stays.
#[test]
fn compact_desk_gives_way_first() {
    let v = of(many(12), ("@50", "main"), "inbox");
    let mut folded = false;
    for h in (6..=40u16).rev() {
        let f = layout(&v, 14, h, &mode(Mode::Compact));
        let t = texts(&f);
        let alone = |id: &str| f.rows.iter().any(|r| r.covers.first().is_some_and(|c| c.1 == id) && !r.text().contains('+'));
        if ["@2", "@11", "@12"].iter().all(|x| alone(x)) {
            continue;
        }
        // WORKING lost a card: no desk tab but the own has a row.
        for d in ["@51", "@52", "@53", "@56", "@57", "@59", "@60", "@61"] {
            assert!(!alone(d), "14x{h}: {d} {t:#?}");
        }
        folded = true;
    }
    assert!(folded, "some height cuts WORKING");
}

/// The frames for Mack (`cargo test --lib desk_frames_for_review --
/// --ignored`): the inbox Full 44x60 and 44x24, by space Full 44x60, the
/// inbox 30x36, Compact 14x44, Rail 4x44, each with three desk tabs
/// (working at 40%, idle 12m, idle 3h) and the usual mix.
#[test]
#[ignore]
fn desk_frames_for_review() {
    let inbox = of(three(), ("@2", "main"), "inbox");
    let spaces = of(three(), ("@2", "main"), "");
    let mut out = String::new();
    for (name, v, w, h, o) in [
        ("Inbox Full 44x60", &inbox, 44u16, 60u16, Opts::default()),
        ("Inbox Full 44x24 (short)", &inbox, 44, 24, Opts::default()),
        ("By space Full 44x60", &spaces, 44, 60, Opts::default()),
        ("Inbox Full 30x36 (narrow)", &inbox, 30, 36, Opts::default()),
        ("Inbox Compact 14x44", &inbox, 14, 44, mode(Mode::Compact)),
        ("Inbox Rail 4x44", &inbox, 4, 44, mode(Mode::Rail)),
        ("By space Compact 14x44", &spaces, 14, 44, mode(Mode::Compact)),
    ] {
        let f = layout(v, w, h, &o);
        out.push_str(&format!("=== {name} ({w}x{h}, step {}, agents step {}) ===\n", f.step, f.agents_step));
        for r in &f.rows {
            out.push('|');
            out.push_str(&initials(&r.text()));
            out.push_str("|\n");
        }
        out.push('\n');
    }
    let path = std::env::var("UNIT_L_FRAMES").unwrap_or_else(|_| "/private/tmp/claude-501/s/412011989078/scratchpad/unit-l-frames.txt".into());
    std::fs::write(path, out).unwrap();
}
