//! THE MASTER'S ROW ([`super::super::master`]): one line right above PARKED
//! in both views (compact and rail: above the space caps), what it says in
//! each state, when it gives way; and the agent behind it nowhere else,
//! whatever it does.

use super::inbox::{ag, built_of, fits, inbox_rows, mode};
use super::shelf::full_view;
use super::*;
use crate::bands::{listed, BandOpts};
use crate::menu::rows::{build_rows, Data, Row as MenuRow, Tab};
use crate::overview::model as board;
use crate::sidebar::layout::Mode;

const VIEWS: [&str; 2] = ["inbox", "spaces"];
const ON_IT: (&str, &str) = ("@99", "master");
const ELSEWHERE: (&str, &str) = ("@2", "main");

/// The master's window in `state` with `more` options, as live: in the
/// hidden `master` session, a stray letter and prompt stamp on it.
fn master(state: &str, more: &[(&str, &str)]) -> String {
    let mut set = vec![("master", "1"), ("space_hidden", "1"), ("active", "1"), ("key", "z")];
    set.extend_from_slice(more);
    ag("master", 1, "@99", state, "Whatever its tab says", 60, &set)
}

/// The inbox fixture plus a failed and a done agent, so every band shows.
fn rows() -> Vec<String> {
    let mut v = inbox_rows();
    v.push(ag("school", 4, "@24", "failed", "Broken build", 50, &[("detail_kind", "fail"), ("detail", "3 tests failed"), ("space_index", "3")]));
    v.push(ag("school", 5, "@25", "done", "Finished essay", 40, &[("space_index", "3")]));
    v
}

fn with(m: Option<String>, here: (&str, &str), view: &str) -> ViewModel {
    built_of(rows().into_iter().chain(m).collect(), here, "all", view)
}

fn working() -> String {
    master("running", &[("detail_kind", "run"), ("detail", "Reading what every agent said in the last hour")])
}

/// The one row of `f` that goes to the master, checked to be `f.master`.
fn at(f: &Frame) -> usize {
    let hits: Vec<usize> = (0..f.rows.len()).filter(|&y| f.rows[y].targets.iter().any(|t| t.2 == Target::Master)).collect();
    assert_eq!(hits, f.master.clone().collect::<Vec<_>>(), "{:#?}", texts(f));
    assert_eq!(hits.len(), 1, "{:#?}", texts(f));
    hits[0]
}

fn ink_of(r: &Row, text: &str) -> Ink {
    r.segs.iter().find(|s| s.text.contains(text)).unwrap_or_else(|| panic!("{text}: {r:?}")).fg
}

/// Every state in the full layout, both views: the name whole, the state on
/// the right, on the dock's panel, still, standing for no agent; the row
/// right above PARKED.
#[test]
fn the_full_row_says_its_state() {
    assert_eq!(dwidth(super::super::master::MARK), 1);
    let ask = [("detail_kind", "perm"), ("detail", "Bash rm")];
    let cases = [
        (Some(master("idle", &[])), ""),
        (Some(master("done", &[("detail", "All told")])), ""),
        (Some(working()), "› Reading what ever…"),
        (Some(master("running", &[])), "› working"),
        (Some(master("needs-input", &ask)), "waits for you"),
        (Some(master("failed", &[("detail_kind", "fail"), ("detail", "API error")])), "waits for you"),
        (None, ""),
    ];
    for view in VIEWS {
        for (m, says) in &cases {
            let v = with(m.clone(), ELSEWHERE, view);
            let f = layout(&v, 36, 60, &Opts::default());
            let y = at(&f);
            let (r, t) = (&f.rows[y], texts(&f));
            assert_eq!(t[y], format!("   ◆  master{says:>22}  "), "{view}");
            assert!(t[y + 1].starts_with("  PARKED"), "{view}: {t:#?}");
            assert_eq!((r.bg, r.anim, r.covers.len()), (Some(Ink::Pal(PANEL)), false, 0));
            assert_eq!(r.targets, [(0, 36, Target::Master)]);
            let ink = Ink::Pal(if m.is_some() { "text" } else { dim(true) });
            assert_eq!(ink_of(r, "master"), ink, "{view} {says}");
            assert!(r.segs.iter().all(|s| !s.bold), "{r:?}");
            if says.starts_with("waits") {
                assert_eq!(ink_of(r, "waits"), Ink::Pal("sub"), "plain words, no state colour");
            }
        }
    }
    // Narrow: the words give way, never the name.
    let v = with(Some(master("needs-input", &ask)), ELSEWHERE, "spaces");
    let line = |v: &ViewModel, w: u16| { let f = layout(v, w, 60, &Opts::default()); texts(&f)[at(&f)].trim_end().to_string() };
    assert_eq!((line(&v, 29).as_str(), line(&v, 24).as_str(), line(&v, 16).as_str()), ("   ◆  master  waits for you", "   ◆  master     waits", "   ◆  master"));
    let v = with(Some(working()), ELSEWHERE, "spaces");
    assert_eq!((line(&v, 24).as_str(), line(&v, 17).as_str()), ("   ◆  master  › Readi…", "   ◆  master  ›"));
}

/// He is on it: the client's own lift (its ground, the lavender rail and
/// edge, the name bold), and no other row wears it.
#[test]
fn it_is_lifted_while_he_is_on_it() {
    for view in VIEWS {
        for m in [master("idle", &[]), working()] {
            let f = layout(&with(Some(m), ON_IT, view), 36, 60, &Opts::default());
            let y = at(&f);
            let r = &f.rows[y];
            assert_eq!(r.bg, Some(Ink::Pal(MINE_BG)));
            assert!(r.segs.contains(&seg(RAIL, MINE_HUE)) && r.segs.contains(&seg(MINE, MINE_HUE)) && r.segs.contains(&bold("master", "text")), "{r:?}");
            assert!(f.rows.iter().enumerate().all(|(i, r)| i == y || r.bg != Some(Ink::Pal(MINE_BG))), "{:#?}", texts(&f));
        }
    }
}

/// The shelf: under SETTLE and NEXT, right above PARKED and CLOSED; with
/// nothing parked, above CLOSED; with nothing under SETTLE, above its header,
/// never between it and its rows; on a quiet day above the corner's line.
#[test]
fn its_place_on_the_shelf() {
    let order = |v: &ViewModel| -> Vec<String> {
        let f = layout(v, 44, 70, &Opts::default());
        let t = texts(&f);
        at(&f);
        f.dock.clone().filter_map(|y| t[y].split_whitespace().next().map(String::from)).filter(|w| !w.contains(['▄', '▀'])).collect()
    };
    let mut v = full_view();
    let all = order(&v);
    assert_eq!((all[0].as_str(), &all[all.len() - 4..]), ("SETTLE", &["NEXT".to_string(), "◆".into(), "PARKED".into(), "CLOSED".into()][..]));
    let n = all.len();
    v.parked.retain(|p| p.wake_at.is_some());
    assert_eq!(order(&v)[n - 4..], ["NEXT", "◆", "CLOSED"]);
    v.closed = None;
    assert_eq!(order(&v)[n - 4..], ["◆", "NEXT"]);
    v.parked.clear();
    assert_eq!(order(&v)[..2], ["◆", "SETTLE"]);
    let mut quiet = with(None, ELSEWHERE, "inbox");
    quiet.parked.clear();
    let f = layout(&quiet, 44, 70, &Opts::default());
    assert_eq!(f.parked.start, at(&f) + 1);
}

/// Compact and rail: its own row on top of the dock's, the state in the
/// mark's colour; dim when not running; lifted when he is on it.
#[test]
fn compact_and_rail_say_it_in_the_marks_colour() {
    let look = |m: Option<String>, here, w: u16, md: Mode| {
        let f = layout(&with(m, here, "spaces"), w, 40, &mode(md));
        let y = at(&f);
        assert_eq!((f.dock.start, f.spaces.start), (y, y + 1), "{:#?}", texts(&f));
        assert!(!f.parked.is_empty() && texts(&f)[f.parked.start].contains('P'), "{:#?}", texts(&f));
        assert!(!f.rows[y].anim && f.rows[y].covers.is_empty());
        (texts(&f)[y].clone(), f.rows[y].clone())
    };
    let cases = [
        (Some(master("idle", &[])), Ink::Pal("sub")),
        (Some(master("done", &[])), Ink::Pal("sub")),
        (Some(working()), Ink::Pal("blue")),
        (Some(master("needs-input", &[])), Ink::Pal("yellow")),
        (Some(master("failed", &[])), Ink::Pal("red")),
        (None, Ink::Pal(dim(true))),
    ];
    for (m, ink) in cases {
        let (t, r) = look(m.clone(), ELSEWHERE, 14, Mode::Compact);
        assert_eq!((t.as_str(), ink_of(&r, "◆")), (" ◆ master     ", ink));
        assert_eq!(ink_of(&r, "master"), Ink::Pal(if m.is_some() { "sub" } else { dim(true) }));
        let (t, r) = look(m, ELSEWHERE, 4, Mode::Rail);
        assert_eq!((t.as_str(), ink_of(&r, "◆")), ("  ◆ ", ink));
    }
    let (t, r) = look(Some(master("idle", &[])), ON_IT, 14, Mode::Compact);
    assert_eq!((t.as_str(), r.bg), (" ◆ master     ", Some(Ink::Pal(MINE_BG))));
    let (t, r) = look(Some(working()), ON_IT, 4, Mode::Rail);
    assert_eq!((t.as_str(), r.bg, ink_of(&r, "◆")), ("▌ ◆ ", Some(Ink::Pal(MINE_BG)), Ink::Pal("blue")));
}

/// Very few rows, no bar (the classic title on top): title, count, master,
/// PARKED at 4; the title goes at 3; the master at 2.
#[test]
fn few_rows() {
    for view in VIEWS {
        let v = with(Some(working()), ELSEWHERE, view);
        let at_h = |h: u16, o: &Opts| {
            let f = layout(&v, 36, h, o);
            fits(&f, 36, h, view);
            f
        };
        let o = Opts::default();
        let title = texts(&at_h(20, &o))[0].clone();
        let (six, four, three, two) = (at_h(6, &o), at_h(4, &o), at_h(3, &o), at_h(2, &o));
        assert_eq!((at(&six), six.parked.clone()), (4, 5..6), "{view}");
        assert_eq!((texts(&four)[0].clone(), at(&four), four.parked.clone()), (title.clone(), 2, 3..4), "{view}");
        assert_eq!((at(&three), three.parked.clone()), (1, 2..3), "{view}: {:#?}", texts(&three));
        assert_ne!(texts(&three)[0], title);
        assert_eq!((texts(&two)[0].clone(), two.master.is_empty()), (title, true), "{view}");
        assert!(at_h(1, &o).master.is_empty());
        // A pause banner (from 4 rows) takes the row it needs; with one to
        // spare both show.
        let paused = Opts { pause: Some(Phase::Safe { labels: vec!["x".into()] }), ..Opts::default() };
        let f = at_h(4, &paused);
        assert!(f.master.is_empty() && f.pause == (0..1), "{view}: {:#?}", texts(&f));
        at(&at_h(5, &paused));
        // The key-table marks too: a key press waits on them.
        let armed = Opts { bar: Bar { prefix: true, ..demo_bar() }, ..Opts::default() };
        assert!(at_h(3, &armed).master.is_empty() && texts(&at_h(3, &armed))[0].contains("prefix"), "{view}");
        at(&at_h(4, &armed));
    }
}

/// Every short height (and two tall), every mode, both views: exactly the frame, the master at most
/// once and always from 6 rows, on no row of another section; no toast or
/// message on it. As rows run short the spaces give way before it.
#[test]
fn every_size_fits_and_nothing_covers_it() {
    let toasts: Vec<Toast> = (1..6).map(|n| toast_n(n, Kind::Warn, LONG)).collect();
    for view in VIEWS {
        for here in [ELSEWHERE, ON_IT] {
            let v = with(Some(working()), here, view);
            for (md, widths) in [(Mode::Full, vec![7u16, 16, 24, 36, 60]), (Mode::Compact, vec![10, 14, 18]), (Mode::Rail, vec![3, 4])] {
                for w in widths {
                    for h in (1..=20u16).chain([30, 48]) {
                        for loud in [false, true] {
                            let ctx = format!("{view} {md:?} {w}x{h} {loud}");
                            let bar = Bar { toasts: if loud { toasts.clone() } else { Vec::new() }, ..demo_bar() };
                            let f = layout(&v, w, h, &Opts { bar, msg: loud.then(|| "parking x…".to_string()), ..mode(md) });
                            fits(&f, w, h, &ctx);
                            if h >= 6 || !f.master.is_empty() {
                                let y = at(&f);
                                assert!(!f.toast.contains(&y) && f.said != Some(y), "{ctx}: {:#?}", texts(&f));
                                assert!(!f.spaces.contains(&y) && !f.parked.contains(&y) && f.dock.contains(&y), "{ctx}");
                                assert!(y >= f.agents.end && (f.parked.is_empty() || y < f.parked.start), "{ctx}");
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Whatever the master does, everything else is what it is without it: the
/// view (NEEDS YOU, counts, spaces, parked, letters as assigned), the bands
/// and the stepping order, the menu, the overview, the log; and in the
/// frame only its own row changes.
#[test]
fn nothing_else_knows_of_it() {
    let snap_of = |m: Option<String>, view: &str| {
        let mut client = vec![String::new(), "client".into(), CLIENT.into(), "@2".into(), "main".into(), "on".into(), "all".into(), String::new(), String::new()];
        client.extend((0..crate::tmux::STATUS_FORMATS.len()).map(|i| if i == 40 { view.to_string() } else { String::new() }));
        // (Its window comes first, as a session's named early in the list.)
        let all: Vec<String> = m.into_iter().chain(rows()).chain([client.join("\x1f")]).collect();
        Snapshot::parse_at(&all.join("\n"), NOW)
    };
    let menu = |s: &Snapshot| {
        let d = Data::build(s, Some(CLIENT), NOW as f64, &Collator::new("en_US.UTF-8"), None, Some(1.0));
        let of = |r: &MenuRow| match r {
            MenuRow::Group { name, .. } => format!("-- {name}"),
            r => format!("{:?} {:?}", r.key(), r.agent().map(|a| (&a.window_id, &a.state))),
        };
        let shown: Vec<Vec<String>> = Tab::ALL.iter().map(|&t| build_rows(&d, t, "").iter().map(of).collect()).collect();
        (shown, d.letters, d.last, format!("{:?}", d.key_writes))
    };
    let order = |v: &ViewModel| {
        let v = crate::sidebar::order::prepare(v);
        listed(&v, v.view, BandOpts::of(&v)).iter().map(|l| (l.window_id.to_string(), l.session.to_string())).collect::<Vec<_>>()
    };
    let deck = |v: &ViewModel| {
        let v = board::prepare(v);
        board::board(&v).cards().map(|t| (t.agent.window_id.clone(), t.mood)).collect::<Vec<_>>()
    };
    for view in VIEWS {
        let (none, base) = (snap_of(None, view), with(None, ELSEWHERE, view));
        assert!(!base.needs.is_empty() && !order(&base).is_empty() && deck(&base).len() > 5);
        for state in ["needs-input", "failed", "done", "running", "idle"] {
            for more in [vec![], vec![("pinned", "5")], vec![("kept", "5")], vec![("settle", "settle")], vec![("path", "/x/desk")]] {
                let ctx = format!("{view} {state} {more:?}");
                let m = master(state, &more);
                let (snap, mut v) = (snap_of(Some(m.clone()), view), with(Some(m), ELSEWHERE, view));
                assert_eq!(snap.windows, none.windows, "{ctx}");
                assert_eq!(menu(&snap), menu(&none), "{ctx}");
                assert_eq!((order(&v), deck(&v)), (order(&base), deck(&base)), "{ctx}");
                for (w, md) in [(36, Mode::Full), (14, Mode::Compact), (4, Mode::Rail)] {
                    for h in [60, 24, 9] {
                        let (a, b) = (layout(&v, w, h, &mode(md)), layout(&base, w, h, &mode(md)));
                        assert_eq!(at(&a), at(&b), "{ctx}");
                        assert!((0..a.rows.len()).all(|y| y == at(&a) || a.rows[y] == b.rows[y]), "{ctx} {md:?}: {:#?}", texts(&a));
                        assert_eq!(a.spin, b.spin, "{ctx}: it never animates");
                    }
                }
                assert!(v.master.take().is_some_and(|a| a.letter.is_none() && a.slot.is_none()), "{ctx}");
                assert_eq!(v, base, "{ctx}");
            }
        }
    }
    // The log, by its window and by its session (one that is gone).
    let ev = |win: &str, s: &str| crate::events::Event { epoch: NOW, window_id: win.into(), session: s.into(), index: 1, state: "done".into(), prev_state: "running".into(), detail_kind: String::new(), title: "t".into(), detail: String::new() };
    let args = BuildArgs { client: Some(CLIENT), now: NOW as f64, collator: &Collator::new("C"), git: None, log: vec![ev("@99", "elsewhere"), ev("@98", "master"), ev("@3", "main")], watcher_age: None };
    let v = ViewModel::build(&snap_of(Some(master("done", &[])), "inbox"), args);
    assert_eq!(v.log.iter().map(|l| l.event.window_id.as_str()).collect::<Vec<_>>(), ["@3"]);
}

/// Before its mark is set the window is only one in a hidden session: still
/// nowhere, and the row dim.
#[test]
fn unmarked_yet_it_is_hidden() {
    let v = with(Some(ag("master", 1, "@99", "idle", "x", 5, &[("space_hidden", "1")])), ELSEWHERE, "spaces");
    assert_eq!(v, with(None, ELSEWHERE, "spaces"));
}

/// The rendered rows, for a look: `cargo test --lib renders_for_a_look -- --ignored --nocapture`.
#[test]
#[ignore]
fn renders_for_a_look() {
    for (view, w, h, md) in [("spaces", 36, 40, Mode::Full), ("inbox", 36, 40, Mode::Full), ("spaces", 14, 34, Mode::Compact), ("spaces", 4, 34, Mode::Rail), ("spaces", 36, 4, Mode::Full), ("spaces", 36, 3, Mode::Full)] {
        let f = layout(&with(Some(working()), ELSEWHERE, view), w, h, &Opts { bar: demo_bar(), ..mode(md) });
        println!("-- {view} {md:?} {w}x{h}\n{}", texts(&f).join("|\n"));
    }
}
