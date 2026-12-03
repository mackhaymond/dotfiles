//! The compact and rail renderers: exact sizes at any width and height,
//! letters on screen, targets on the right windows, NEEDS YOU first,
//! nothing animated, and the overflow order.

use super::super::{paint, to_ansi};
use super::*;
use crate::collate::Collator;
use crate::sidebar::status::Kind;
use crate::tmux::tests::row;
use crate::tmux::Snapshot;
use crate::view::BuildArgs;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

const NOW: i64 = 1_000_000;
const CLIENT: &str = "/dev/ttys999";

fn since(ago: i64, st: &str) -> String {
    format!("{} {st}", NOW - ago)
}

/// A realistic day, `@spaces` on, every space shown, the client on @2:
///
/// - main (⌘1, lavender): home @1; @2 working (the client's), @3 asking for
///   11m, @4 idle with a fresh done turn, @5 an abby parent of 3 kids (@6 @7
///   @8), @9 and @10 idle; shells @11 (a prompt) and @12 (nvim);
/// - pdf (⌘2, teal): home @20; @21 working, @22 failed just now; shell @23;
/// - notes (⌘3, pink): home @30; @31 idle and PINNED (⌥W 1), @32 idle;
///   shell @33;
/// - errands (⌘4, no colour): home @40; @41 done.
///
/// One tab parked.
fn day_rows() -> Vec<String> {
    let s = |state: &str, ago: i64| since(ago, state);
    let main = [("space_index", "1"), ("space_color", "#b4befe")];
    let pdf = [("space_index", "2"), ("space_color", "#94e2d5")];
    let notes = [("space_index", "3"), ("space_color", "#f5c2e7")];
    let errands = [("space_index", "4")];
    let agent = |sess: &str, i: u32, id: &str, sp: &[(&str, &str)], st: &str, title: &str, ago: i64, more: &[(&str, &str)]| {
        let since = s(st, ago);
        let mut set: Vec<(&str, &str)> = vec![("state", st), ("summary", title), ("since", &since), ("kind", "claude")];
        set.extend_from_slice(sp);
        set.extend_from_slice(more);
        row(sess, i, id, &set)
    };
    let shell = |sess: &str, i: u32, id: &str, sp: &[(&str, &str)], path: &str| {
        let mut set: Vec<(&str, &str)> = vec![("path", path)];
        set.extend_from_slice(sp);
        row(sess, i, id, &set)
    };
    let home = |sess: &str, id: &str, sp: &[(&str, &str)]| {
        let mut set: Vec<(&str, &str)> = vec![("home", "1")];
        set.extend_from_slice(sp);
        row(sess, 0, id, &set)
    };
    vec![
        home("main", "@1", &main),
        agent("main", 1, "@2", &main, "running", "agent-ui/Compact sidebar renderer", 90, &[("detail_kind", "run"), ("detail", "Edit compact.rs")]),
        agent("main", 2, "@3", &main, "needs-input", "tmux/Kua Yu focus timing", 660, &[("detail_kind", "ask"), ("detail", "Which deck?")]),
        agent("main", 3, "@4", &main, "idle", "Commodities Job Tracker", 120, &[("detail_kind", "done"), ("detail", "7 fixes applied")]),
        agent("main", 4, "@5", &main, "running", "Abby orchestrator", 300, &[("harness", "abby"), ("kids", "3 2")]),
        agent("main", 5, "@6", &main, "running", "Parser kid", 200, &[("child", "@5")]),
        agent("main", 6, "@7", &main, "idle", "Docs kid", 200, &[("child", "@5")]),
        agent("main", 7, "@8", &main, "running", "Tests kid", 200, &[("child", "@5")]),
        agent("main", 8, "@9", &main, "idle", "Notch Tasks Orchestrator", 3000, &[]),
        agent("main", 9, "@10", &main, "idle", "Lost suit jacket", 4000, &[]),
        shell("main", 10, "@11", &main, "/x/agent-ui"),
        shell("main", 11, "@12", &main, "/x/agent-ui").replacen("zsh", "nvim", 1),
        home("pdf", "@20", &pdf),
        agent("pdf", 1, "@21", &pdf, "running", "pdfpane/Sixel page cache", 40, &[]),
        agent("pdf", 2, "@22", &pdf, "failed", "pdfpane/Render test", 20, &[]),
        shell("pdf", 3, "@23", &pdf, "/x/pdfpane"),
        home("notes", "@30", &notes),
        agent("notes", 1, "@31", &notes, "idle", "Canvas Syllabus", 600, &[("pinned", "100"), ("pin_key", "1")]),
        agent("notes", 2, "@32", &notes, "idle", "Reading list", 900, &[]),
        shell("notes", 3, "@33", &notes, "/x/notes"),
        home("errands", "@40", &errands),
        agent("errands", 1, "@41", &errands, "done", "Grocery list", 60, &[]),
        row("stash", 1, "@901", &[("summary", "x"), ("stash_label", "Parked one"), ("stash_ts", "5")]),
    ]
}

/// [`day_rows`] (plus `extra`) as the sidebar builds it: letters assigned
/// as `letters::of_view` gives them.
fn view_of(extra: Vec<String>, here: &str) -> ViewModel {
    let mut rows = day_rows();
    rows.extend(extra);
    view_of_rows(rows, here)
}

/// `rows` as the sidebar builds them (letters, pin keys), the client on
/// `here`.
fn view_of_rows(mut rows: Vec<String>, here: &str) -> ViewModel {
    let session = rows.iter().find(|r| r.split('\x1f').nth(2) == Some(here)).and_then(|r| r.split('\x1f').next()).unwrap().to_string();
    rows.push(format!("\x1fclient\x1f{CLIENT}\x1f{here}\x1f{session}\x1fon\x1fall\x1f"));
    let snap = Snapshot::parse(&rows.join("\n"));
    let c = Collator::new("en_US.UTF-8");
    let args = BuildArgs { client: Some(CLIENT), now: NOW as f64, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) };
    let mut v = ViewModel::build(&snap, args);
    let got = crate::menu::letters::of_view(&snap, &v, None).letters;
    for x in v.spaces.iter_mut().flat_map(|s| s.agents.iter_mut().chain(s.plain.iter_mut())) {
        x.letter = got.get(&x.window_id).copied();
    }
    for n in v.needs.iter_mut() {
        n.agent.letter = got.get(&n.agent.window_id).copied();
    }
    v.apply_scope(&snap);
    // The pins' ⌥W digits, as the UIs give them.
    let keys: std::collections::HashMap<String, u8> = v.pinned_agents().iter().take(9).zip(1u8..).map(|(a, n)| (a.window_id.clone(), n)).collect();
    crate::view::Agent::set_pin_keys(&mut v, &keys);
    v
}

fn day() -> ViewModel {
    view_of(Vec::new(), "@2")
}

fn usage_bar() -> Bar {
    Bar {
        usage: vec![
            Usage { label: "S".into(), text: "13% (-38%)".into(), used: Some(13.0), expected: Some(51.0), delta: Some(-38), ..Usage::default() },
            Usage { label: "W".into(), text: "60% (+17%)".into(), used: Some(60.0), expected: Some(43.0), delta: Some(17), ..Usage::default() },
        ],
        ..Bar::default()
    }
}

fn opts(mode: Mode) -> Opts {
    Opts { mode, bar: usage_bar(), now: Some(NOW as f64), ..Opts::default() }
}

fn texts(f: &Frame) -> Vec<String> {
    f.rows.iter().map(|r| r.text()).collect()
}

fn win_of(t: &Target) -> Option<&str> {
    match t {
        Target::Go { win, .. } | Target::Shell { win, .. } => Some(win),
        _ => None,
    }
}

/// The rows whose whole-row (or first) target is `win`.
fn rows_of(f: &Frame, win: &str) -> Vec<usize> {
    (0..f.rows.len()).filter(|&y| f.rows[y].targets.iter().any(|(_, _, t)| win_of(t) == Some(win))).collect()
}

/// Exactly `h` rows of exactly `w` cells, every target inside the row,
/// nothing animated.
fn check_shape(f: &Frame, w: u16, h: u16, ctx: &str) {
    assert_eq!(f.rows.len(), usize::from(h), "{ctx}: rows");
    for (y, r) in f.rows.iter().enumerate() {
        assert_eq!(dwidth(&r.text()), usize::from(w), "{ctx}: row {y} {:?}", r.text());
        assert!(!r.anim, "{ctx}: row {y} animates");
        for (a, b, t) in &r.targets {
            assert!(a < b && *b <= w, "{ctx}: row {y} target {a}..{b} {t:?}");
        }
    }
    assert!(!f.spin, "{ctx}: spin");
    for range in [&f.pause, &f.limit, &f.status, &f.needs, &f.agents, &f.pinned, &f.dock, &f.spaces, &f.toast] {
        assert!(range.start <= range.end && range.end <= usize::from(h), "{ctx}: {range:?}");
    }
}

#[test]
fn compact_frames_are_exactly_their_size() {
    let v = day();
    let paused = Opts { pause: Some(Phase::Stopping { stopped: 2, n: 5, working: vec!["x".into()], held: vec![] }), ..opts(Mode::Compact) };
    let jump = Opts { bar: Bar { jump: true, ..usage_bar() }, ..opts(Mode::Compact) };
    for mode in [Mode::Compact, Mode::Rail] {
        for o in [opts(mode), Opts { mode, ..paused.clone() }, Opts { mode, ..jump.clone() }, Opts { mode, ..Opts::default() }] {
            for (w, h) in [(14, 40), (4, 40), (34, 40), (1, 5), (0, 0), (0, 3), (2, 2), (3, 1), (14, 1), (14, 2), (5, 9)] {
                check_shape(&layout(&v, w, h, &o), w, h, &format!("{mode:?} {w}x{h}"));
            }
            for w in 0..=20u16 {
                for h in 0..=44u16 {
                    check_shape(&layout(&v, w, h, &o), w, h, &format!("{mode:?} {w}x{h}"));
                }
            }
        }
    }
    // The empty view too.
    let empty = view_of(Vec::new(), "@1");
    let mut none = empty.clone();
    none.spaces.clear();
    none.needs.clear();
    none.parked.clear();
    for v in [empty, none] {
        for (w, h) in [(14, 40), (4, 40), (1, 5), (0, 0)] {
            check_shape(&layout(&v, w, h, &opts(Mode::Compact)), w, h, "empty");
            check_shape(&layout(&v, w, h, &opts(Mode::Rail)), w, h, "empty rail");
        }
    }
}

/// Every lettered agent and shell (kids aside: they fold under their parent)
/// shows its letter, in both modes, at full height.
#[test]
fn the_letters_are_on_screen() {
    let v = day();
    for mode in [Mode::Compact, Mode::Rail] {
        let w = if mode == Mode::Rail { 4 } else { 14 };
        let f = layout(&v, w, 40, &opts(mode));
        let t = texts(&f);
        let all = v.spaces.iter().flat_map(|s| s.agents.iter().chain(s.plain.iter()));
        for a in all.filter(|a| a.child_of.is_none()) {
            let Some(l) = a.letter else { continue };
            let ys = rows_of(&f, &a.window_id);
            assert!(!ys.is_empty(), "{mode:?}: no row for {} {t:#?}", a.window_id);
            assert!(ys.iter().any(|&y| t[y].contains(&l.to_string())), "{mode:?}: {l} for {} {t:#?}", a.window_id);
        }
    }
}

#[test]
fn targets_go_to_their_windows() {
    let v = day();
    let f = layout(&v, 14, 40, &opts(Mode::Compact));
    let t = texts(&f);
    // An agent row: the whole row goes to it.
    let y = t.iter().position(|r| r.contains("Sixel")).unwrap();
    for x in 0..14 {
        assert_eq!(f.target(x, y as u16).and_then(win_of), Some("@21"), "{:?}", t[y]);
    }
    // The shells' row: each cap goes to its own shell.
    let y = t.iter().position(|r| r.starts_with('❯')).unwrap();
    let caps: Vec<&str> = f.rows[y].targets.iter().filter_map(|(_, _, t)| win_of(t)).collect();
    assert_eq!(caps, vec!["@11", "@12"], "{:?}", t[y]);
    for (a, b, tg) in &f.rows[y].targets {
        let letter = v.spaces.iter().flat_map(|s| s.plain.iter()).find(|s| Some(s.window_id.as_str()) == win_of(tg)).unwrap().letter.unwrap();
        let cells: String = t[y].chars().skip(usize::from(*a)).take(usize::from(b - a)).collect();
        assert_eq!(cells.trim(), letter.to_string());
    }
    // A space header and a dock cap: that space.
    let y = t.iter().position(|r| r.contains("pdf") && !r.contains("Sixel")).unwrap();
    assert_eq!(f.target(5, y as u16), Some(&Target::Session("pdf".into())));
    let dock: Vec<&Target> = f.rows[f.spaces.clone()].iter().flat_map(|r| r.targets.iter().map(|(_, _, t)| t)).collect();
    for s in ["main", "pdf", "notes", "errands"] {
        assert!(dock.contains(&&Target::Session(s.into())), "{dock:?}");
    }
    // PARKED's count: the stash.
    assert!(!f.parked.is_empty());
    assert!(f.rows[f.parked.start].targets.iter().any(|(_, _, t)| *t == Target::Stash));
    // The rail: the same windows per cap.
    let r = layout(&v, 4, 40, &opts(Mode::Rail));
    for win in ["@2", "@3", "@21", "@22", "@11", "@12", "@31"] {
        assert!(!rows_of(&r, win).is_empty(), "rail: {win}");
    }
}

#[test]
fn needs_you_comes_first() {
    let v = day();
    // Asking, failed, and a done turn not yet seen.
    assert_eq!(v.needs.iter().map(|n| n.agent.window_id.as_str()).collect::<std::collections::BTreeSet<_>>(), ["@22", "@3", "@41"].into());
    for (mode, w) in [(Mode::Compact, 14), (Mode::Rail, 4)] {
        let f = layout(&v, w, 40, &opts(mode));
        assert!(f.needs.end <= f.agents.start && f.needs.len() >= 3, "{mode:?}: {:?} {:?}", f.needs, f.agents);
        for win in ["@3", "@22", "@41"] {
            // Listed in NEEDS YOU only, its need row standing for it.
            let ys = rows_of(&f, win);
            assert_eq!(ys.len(), 1, "{mode:?} {win}: {ys:?} {:#?}", texts(&f));
            assert!(f.needs.contains(&ys[0]), "{mode:?} {win}: {ys:?}");
            assert!(f.rows[ys[0]].covers.iter().any(|c| c.1 == win), "{mode:?} {win}: covered by its need row");
        }
        // errands' only agent asks for nothing but its look: the space keeps
        // its header (compact, headers on) though nothing is listed under it.
        if mode == Mode::Compact {
            assert!(texts(&f)[f.agents.clone()].iter().any(|r| r.contains("errands")), "{:#?}", texts(&f));
        }
    }
    // A space whose every agent is in NEEDS YOU keeps its shells row (and
    // its header).
    let mut all_need = day_rows();
    for r in all_need.iter_mut().filter(|r| r.split('\x1f').nth(2) == Some("@21")) {
        *r = r.replacen("running", "needs-input", 2);
    }
    let w = view_of_rows(all_need, "@2");
    assert!(w.needs.iter().any(|n| n.agent.window_id == "@21"));
    for (mode, width) in [(Mode::Compact, 14), (Mode::Rail, 4)] {
        let f = layout(&w, width, 40, &opts(mode));
        let t = texts(&f);
        assert!(rows_of(&f, "@23").iter().any(|y| f.agents.contains(y)), "{mode:?}: pdf's shell {t:#?}");
        if mode == Mode::Compact {
            assert!(t[f.agents.clone()].iter().any(|r| r.contains("pdf")), "{t:#?}");
        }
        for win in ["@21", "@22"] {
            assert!(rows_of(&f, win).iter().all(|y| f.needs.contains(y)), "{mode:?} {win}");
        }
    }
    // An older wait reads brighter.
    let f = layout(&v, 14, 40, &opts(Mode::Compact));
    let tint = |win: &str| match f.rows[rows_of(&f, win)[0]].bg {
        Some(Ink::Mix(_, pct)) => pct,
        other => panic!("{other:?}"),
    };
    assert!(tint("@3") > tint("@22"), "11m vs 20s");
}

#[test]
fn rows_say_state_mine_kids_and_pins() {
    let v = day();
    let f = layout(&v, 14, 40, &opts(Mode::Compact));
    let t = texts(&f);
    // (NEEDS YOU's or its space's: an agent has one row.)
    let row = |win: &str| rows_of(&f, win)[0];
    // The client's own: lifted, the lavender edge.
    let me = row("@2");
    assert_eq!(f.rows[me].bg, Some(Ink::Pal(MINE_BG)));
    assert!(t[me].ends_with(MINE), "{:?}", t[me]);
    // Working: a solid blue cap and a static glyph.
    assert_eq!(f.rows[me].segs[0].bg, Some(Ink::Pal("blue")));
    assert!(t[me].contains('◐'));
    // Failed red, asking yellow, done green, idle quiet.
    assert_eq!(f.rows[row("@22")].segs[0].bg, Some(Ink::Pal("red")));
    assert_eq!(f.rows[row("@3")].segs[0].bg, Some(Ink::Pal("yellow")));
    assert_eq!(f.rows[row("@41")].segs[0].bg, Some(Ink::Pal("green")));
    assert_eq!(f.rows[row("@4")].segs[0].bg, Some(Ink::Pal("green")), "a fresh done turn");
    assert!(matches!(f.rows[row("@9")].segs[0].bg, Some(Ink::Rgb(..))), "quiet");
    // The parent: its kids' count on its cap; the kids no row of their own.
    assert!(f.rows[row("@5")].segs[0].text.ends_with('³'), "{:?}", f.rows[row("@5")].segs[0]);
    for kid in ["@6", "@7", "@8"] {
        assert!(rows_of(&f, kid).is_empty(), "{kid}");
    }
    // The pinned one first, its ⌥W digit at its end; no PINNED header.
    assert_eq!(f.pinned, f.agents.start..f.agents.start + 1);
    assert!(rows_of(&f, "@31").contains(&f.agents.start));
    assert!(t[f.agents.start].trim_end().ends_with('1'), "{:?}", t[f.agents.start]);
    // Short names: `project/` dropped.
    assert!(t.iter().any(|r| r.contains("Sixel")) && !t.iter().any(|r| r.contains("pdfpane/")));
}

#[test]
fn nothing_animates() {
    let v = day();
    let busy = [
        Phase::Sending { done: 1, n: 4, labels: vec![], held: vec![] },
        Phase::Stopping { stopped: 2, n: 4, working: vec!["a".into()], held: vec![] },
        Phase::Resuming { n: 3, labels: vec![] },
    ];
    for p in busy {
        for (mode, w) in [(Mode::Compact, 14), (Mode::Rail, 4)] {
            for spin in [0, 3, 7] {
                let o = Opts { pause: Some(p.clone()), spin, ..opts(mode) };
                let f = layout(&v, w, 40, &o);
                assert!(!f.spin && f.rows.iter().all(|r| !r.anim));
                assert_eq!(f, layout(&v, w, 40, &Opts { spin: 0, ..o.clone() }), "the spinner frame changes nothing");
                assert!(!texts(&f).iter().any(|r| r.chars().any(|c| super::super::SPIN.iter().any(|s| s.starts_with(c)))));
            }
        }
    }
}

/// Short of rows: the space headers go first, then the idle agents fold,
/// then rows give way to `+N`; NEEDS YOU keeps every entry until no agent
/// row is left; every agent stays shown, folded or counted.
#[test]
fn overflow_drops_headers_then_folds_then_counts() {
    let v = day();
    let mut seen = [false; 4];
    let mut last = 0;
    for h in (1..=40u16).rev() {
        for (mode, w) in [(Mode::Compact, 14u16), (Mode::Rail, 4)] {
            let f = layout(&v, w, h, &opts(mode));
            let t = texts(&f);
            let level = f.agents_step;
            let ctx = format!("{mode:?} {w}x{h} level {level} {t:#?}");
            if mode == Mode::Compact {
                assert!(level >= last, "{ctx}");
                last = level;
                seen[usize::from(level)] = true;
            }
            let heads = f
                .agents
                .clone()
                .filter(|&y| !t[y].starts_with('❯') && matches!(f.rows[y].targets.as_slice(), [(0, _, Target::Session(_))]))
                .count();
            let folds = f.agents.clone().filter(|&y| t[y].starts_with('○')).count();
            match level {
                0 if mode == Mode::Compact => assert!(heads > 0 && folds == 0, "{ctx}"),
                1 => assert!(heads == 0 && folds == 0, "{ctx}"),
                2 => assert!(heads == 0 && folds > 0, "{ctx}"),
                _ => {}
            }
            // NEEDS YOU whole while any agent row stands.
            let agent_rows = f.agents.clone().filter(|&y| !f.rows[y].covers.is_empty()).count();
            let need_rows = f.needs.clone().filter(|&y| f.rows[y].targets.iter().any(|(_, _, t)| matches!(t, Target::Go { .. }))).count();
            if agent_rows > 0 {
                assert_eq!(need_rows, v.needs.len(), "{ctx}");
            }
            // Accounting: every agent shown, folded or counted, once there
            // is a body at all.
            if f.needs.len() + f.agents.len() > 0 {
                let covered: Vec<&(String, String)> = f.rows.iter().flat_map(|r| r.covers.iter()).collect();
                let more = f.rows.iter().any(|r| r.text().contains('+') && r.targets.iter().any(|(_, _, t)| *t == Target::Menu(Some("all"))));
                for a in v.spaces.iter().flat_map(|s| s.agents.iter()) {
                    let key = (a.session.clone(), a.window_id.clone());
                    assert!(covered.contains(&&key) || more && f.agents.is_empty(), "{ctx}: {} lost", a.window_id);
                }
            }
        }
    }
    assert_eq!(seen, [true; 4], "every level reached");
}

/// The usage bar and the key-table marks share the row under the banners;
/// ⌥W armed inverts every cap.
#[test]
fn usage_and_marks() {
    let v = day();
    let f = layout(&v, 14, 40, &opts(Mode::Compact));
    assert_eq!(f.status.len(), 1);
    let top = f.rows[f.status.start].text();
    assert!(top.contains('━') && top.contains("13%"), "{top:?}");
    let jump = Opts { bar: Bar { jump: true, ..usage_bar() }, ..opts(Mode::Compact) };
    let f = layout(&v, 14, 40, &jump);
    let top = f.rows[f.status.start].text();
    assert!(top.starts_with(" ⌥W ") && top.contains('━'), "{top:?}");
    for y in f.agents.clone().filter(|&y| f.rows[y].covers.len() == 1) {
        let cap = &f.rows[y].segs[0];
        assert_eq!((cap.fg, cap.bg), (Ink::Pal(ARMED.0), Some(Ink::Pal(ARMED.1))), "{:?}", f.rows[y].text());
    }
    let prefix = Opts { bar: Bar { prefix: true, ..Bar::default() }, ..opts(Mode::Rail) };
    let f = layout(&v, 4, 40, &prefix);
    assert_eq!(f.rows[f.status.start].text(), " ⌃S ");
}

/// A toast: one row under the top, dismissable, its deadline the frame's;
/// a one-cell glyph in the rail.
#[test]
fn a_toast_is_one_row() {
    let v = day();
    let toast = Toast { seq: 1, at_ms: NOW * 1000, kind: Kind::Ok, ttl: 5.0, client: String::new(), text: "parked it".into(), title: None, action: None };
    for (mode, w) in [(Mode::Compact, 14), (Mode::Rail, 4)] {
        let o = Opts { bar: Bar { toasts: vec![toast.clone()], ..usage_bar() }, ..opts(mode) };
        let f = layout(&v, w, 40, &o);
        assert_eq!(f.toast.len(), 1, "{mode:?}");
        assert_eq!(f.toast_until, Some((NOW + 5) * 1000));
        assert_eq!(f.target(0, f.toast.start as u16), Some(&Target::Toast(toast.id())));
        assert!(f.rows[f.toast.start].text().contains('✓'));
        check_shape(&f, w, 40, "toast");
        let gone = layout(&v, w, 40, &Opts { now: Some((NOW + 6) as f64), ..o });
        assert!(gone.toast.is_empty() && gone.toast_until.is_none());
    }
}

/// The pause banner condenses to a row; settled, a click resumes.
#[test]
fn the_pause_banner_is_one_row() {
    let v = day();
    let o = Opts { pause: Some(Phase::Ready { labels: vec!["a".into(), "b".into()] }), ..opts(Mode::Compact) };
    let f = layout(&v, 14, 40, &o);
    assert_eq!(f.pause, 0..1);
    assert!(f.rows[0].text().contains("2 ready"), "{:?}", f.rows[0].text());
    assert_eq!(f.target(3, 0), Some(&Target::Resume));
}

// ---------------------------------------------------------------- review round 1

/// (1) A usage window far past 100% never underflows a width: the percent
/// goes where it would not leave the bar 3 cells.
#[test]
fn a_huge_usage_percent_fits_any_width() {
    let v = day();
    for used in [100_000.0, 1e300, 250.0, -5.0] {
        let bar = Bar { usage: vec![Usage { label: "S".into(), used: Some(used), delta: Some(9), ..Usage::default() }], ..Bar::default() };
        for marks in [false, true] {
            let bar = Bar { jump: marks, prefix: false, ..bar.clone() };
            for mode in [Mode::Compact, Mode::Rail] {
                for w in 0..=24u16 {
                    for h in [10u16, 12, 40] {
                        let f = layout(&v, w, h, &Opts { bar: bar.clone(), ..opts(mode) });
                        check_shape(&f, w, h, &format!("{used} {marks} {mode:?} {w}x{h}"));
                    }
                }
            }
        }
    }
    let bar = Bar { usage: vec![Usage { label: "S".into(), used: Some(100_000.0), ..Usage::default() }], ..Bar::default() };
    let f = layout(&v, 12, 40, &Opts { bar: bar.clone(), ..opts(Mode::Compact) });
    let top = f.rows[f.status.start].text();
    assert!(!top.contains('%') && top.contains('━'), "{top:?}");
    let f = layout(&v, 18, 40, &Opts { bar, ..opts(Mode::Compact) });
    assert!(f.rows[f.status.start].text().contains("100000%"));
}

/// (2) A kid's ask stands for the KID: its parent keeps its own row in its
/// space, and two asking kids of one parent read apart (`↳` and each
/// kid's task; the parent's letter with each kid's place as a subscript).
#[test]
fn a_kids_ask_keeps_its_parent_listed() {
    let mut rows = day_rows();
    for r in rows.iter_mut().filter(|r| matches!(r.split('\x1f').nth(2), Some("@6" | "@8"))) {
        *r = r.replacen("running", "needs-input", 2);
    }
    let v = view_of_rows(rows, "@2");
    let kids: Vec<&Need> = v.needs.iter().filter(|n| n.via.is_some()).collect();
    assert_eq!(kids.len(), 2, "{:?}", v.needs.iter().map(|n| &n.agent.window_id).collect::<Vec<_>>());
    for (mode, w) in [(Mode::Compact, 14u16), (Mode::Rail, 4)] {
        let f = layout(&v, w, 40, &opts(mode));
        let t = texts(&f);
        // The parent's own row, in its space.
        assert!(rows_of(&f, "@5").iter().any(|y| f.agents.contains(y)), "{mode:?} {t:#?}");
        // Each kid's need row, going to the kid, unlike any other row.
        let mut seen = Vec::new();
        for kid in ["@6", "@8"] {
            let ys = rows_of(&f, kid);
            assert_eq!(ys.len(), 1, "{mode:?} {kid} {t:#?}");
            assert!(f.needs.contains(&ys[0]));
            assert!(t[ys[0]].contains('↳'), "{mode:?} {:?}", t[ys[0]]);
            seen.push(t[ys[0]].clone());
        }
        assert_ne!(seen[0], seen[1], "{mode:?}: two kids' rows look alike");
        if mode == Mode::Compact {
            assert!(seen.iter().any(|r| r.contains("Parser")) && seen.iter().any(|r| r.contains("Tests")), "{seen:?}");
        }
    }
}

/// (3) A window linked into two spaces that asks is ONE agent: listed in
/// NEEDS YOU only, under neither space.
#[test]
fn a_linked_window_in_needs_is_listed_once() {
    let mut rows = day_rows();
    let since = since(660, "needs-input");
    rows.push(row(
        "pdf",
        8,
        "@3",
        &[("state", "needs-input"), ("summary", "tmux/Kua Yu focus timing"), ("since", &since), ("kind", "claude"), ("space_index", "2"),
            ("space_color", "#94e2d5"), ("detail_kind", "ask"), ("detail", "Which deck?")],
    ));
    let v = view_of_rows(rows, "@2");
    assert!(v.spaces.iter().filter(|s| s.agents.iter().any(|a| a.window_id == "@3")).count() == 2, "linked into main and pdf");
    for (mode, w) in [(Mode::Compact, 14u16), (Mode::Rail, 4)] {
        let f = layout(&v, w, 40, &opts(mode));
        let ys = rows_of(&f, "@3");
        assert!(!ys.is_empty() && ys.iter().all(|y| f.needs.contains(y)), "{mode:?} {ys:?} {:#?}", texts(&f));
    }
}

/// (4) The sidebar's message shows over PARKED's row, its chip (and the
/// stash) kept in front; the rail marks it with `…`. Without anything
/// parked, over the dock's last row, no stash target.
#[test]
fn the_message_shows_over_parked() {
    let v = day();
    let msg = "that card just moved · click again";
    let f = layout(&v, 14, 40, &Opts { msg: Some(msg.into()), ..opts(Mode::Compact) });
    let y = f.parked.start;
    let t = f.rows[y].text();
    assert!(t.starts_with(" P1 that card"), "{t:?}");
    check_shape(&f, 14, 40, "msg");
    assert_eq!(f.target(1, y as u16), Some(&Target::Stash));
    assert_eq!(f.target(8, y as u16), None, "the words are not the stash");
    let r = layout(&v, 4, 40, &Opts { msg: Some(msg.into()), ..opts(Mode::Rail) });
    let y = r.parked.start;
    assert_eq!(r.rows[y].text(), "…P1 ");
    assert_eq!(r.target(0, y as u16), None);
    assert_eq!(r.target(2, y as u16), Some(&Target::Stash));
    let mut none = v.clone();
    none.parked.clear();
    let f = layout(&none, 14, 40, &Opts { msg: Some(msg.into()), ..opts(Mode::Compact) });
    let y = f.dock.end - 1;
    assert!(f.parked.is_empty() && f.rows[y].text().starts_with("that card"), "{:?}", f.rows[y].text());
    assert!(!f.rows[y].targets.iter().any(|(_, _, t)| *t == Target::Stash));
    let r = layout(&none, 4, 40, &Opts { msg: Some(msg.into()), ..opts(Mode::Rail) });
    assert_eq!(r.rows[r.dock.end - 1].text(), "tha…");
}

/// (5) A toast lands on a blank row between the body and the dock, never
/// over a need while one is free; with none free, the row under the top.
#[test]
fn a_toast_takes_a_blank_row() {
    let v = day();
    let toast = Toast { seq: 1, at_ms: NOW * 1000, kind: Kind::Ok, ttl: 5.0, client: String::new(), text: "parked it".into(), title: None, action: None };
    for (mode, w) in [(Mode::Compact, 14u16), (Mode::Rail, 4)] {
        for h in 2..=40u16 {
            let o = Opts { bar: Bar { toasts: vec![toast.clone()], ..usage_bar() }, ..opts(mode) };
            let plain = layout(&v, w, h, &opts(mode));
            let f = layout(&v, w, h, &o);
            check_shape(&f, w, h, &format!("toast {mode:?} {h}"));
            let y = f.toast.start;
            assert_eq!(f.toast.len(), 1);
            assert!(y + 1 < usize::from(h));
            let free = (plain.agents.end..plain.dock.start).any(|b| b + 1 < usize::from(h));
            if free {
                assert_eq!(plain.rows[y].text().trim(), "", "{mode:?} {h}: over {:?}", plain.rows[y].text());
                assert!(!f.needs.contains(&y));
            }
        }
    }
}

/// (6) Short frames: the dock keeps one row and yields the rest to NEEDS
/// YOU (three needs here).
#[test]
fn the_dock_yields_to_needs() {
    let v = day();
    assert_eq!(v.needs.len(), 3);
    let o = Opts { bar: Bar::default(), ..opts(Mode::Compact) };
    let need_rows = |f: &Frame| f.needs.clone().filter(|&y| f.rows[y].targets.iter().any(|(_, _, t)| matches!(t, Target::Go { .. }))).count();
    let f = layout(&v, 14, 4, &o);
    assert_eq!(f.dock.len(), 1, "{:#?}", texts(&f));
    assert_eq!(need_rows(&f), 2, "{:#?}", texts(&f));
    assert!(texts(&f)[f.needs.end - 1].contains('+'), "the rest counted: {:#?}", texts(&f));
    assert!(texts(&f)[f.dock.start].contains("P1"), "PARKED kept: {:#?}", texts(&f));
    let f = layout(&v, 14, 3, &o);
    assert_eq!((f.dock.len(), f.needs.len()), (1, 2), "{:#?}", texts(&f));
    // Every need has its row: the dock may take its second row back.
    let f = layout(&v, 14, 6, &o);
    assert!(need_rows(&f) == 3 && f.dock.len() <= 2, "{:#?}", texts(&f));
    let f = layout(&v, 4, 5, &Opts { mode: Mode::Rail, ..o });
    assert_eq!((need_rows(&f), f.dock.len()), (3, 1), "{:#?}", texts(&f));
}

/// (7) A caps row's `+K` and a fold's `○` are targets: the fold's the
/// menu's idle tab, the shells' its All tab.
#[test]
fn the_plus_cells_have_targets() {
    let mut rows = day_rows();
    for i in 0..6u32 {
        rows.push(row("main", 20 + i, &format!("@{}", 60 + i), &[("path", "/x/more"), ("space_index", "1"), ("space_color", "#b4befe")]));
    }
    for i in 0..6u32 {
        let since = since(5000, "idle");
        rows.push(row("main", 30 + i, &format!("@{}", 70 + i), &[("state", "idle"), ("summary", "Idle one"), ("since", &since), ("kind", "claude"),
            ("space_index", "1"), ("space_color", "#b4befe")]));
    }
    let v = view_of_rows(rows, "@2");
    let f = (1..40u16).rev().map(|h| layout(&v, 14, h, &opts(Mode::Compact))).find(|f| f.agents_step == 2).expect("a folded frame");
    let t = texts(&f);
    let target_of = |y: usize, c: char| {
        let x = t[y].chars().take_while(|&ch| ch != c).map(|ch| dwidth(&ch.to_string())).sum::<usize>();
        f.target(x as u16, y as u16).cloned()
    };
    let fold = f.agents.clone().find(|&y| t[y].starts_with('○')).expect("a fold row");
    assert_eq!(f.target(0, fold as u16), Some(&Target::Menu(Some("idle"))));
    assert!(t[fold].contains('+'), "{:?}", t[fold]);
    assert_eq!(target_of(fold, '+'), Some(Target::Menu(Some("idle"))), "{:?}", t[fold]);
    let shells = f.agents.clone().find(|&y| t[y].starts_with('❯') && t[y].contains('+')).expect("a crowded shells row");
    assert_eq!(target_of(shells, '+'), Some(Target::Menu(Some("all"))), "{:?}", t[shells]);
}

fn render(f: &Frame) -> (String, String) {
    let mut buf = Buffer::empty(Rect::new(0, 0, f.width, f.height));
    paint(f, &mut buf);
    let plain = texts(f).iter().map(|r| format!("|{r}|")).collect::<Vec<_>>().join("\n");
    (plain, to_ansi(&buf))
}

/// `cargo test --lib compact -- --ignored --nocapture`: the day at 14x40 and
/// 4x40 (and short), plain and in colour.
#[test]
#[ignore]
fn print_renders() {
    let v = day();
    let toast = Toast { seq: 1, at_ms: NOW * 1000, kind: Kind::Ok, ttl: 5.0, client: String::new(), text: "parked it".into(), title: None, action: None };
    let toasted = |mode| Opts { bar: Bar { toasts: vec![toast.clone()], jump: true, ..usage_bar() }, ..opts(mode) };
    let frames = [
        (Mode::Compact, 14, 40, opts(Mode::Compact)),
        (Mode::Rail, 4, 40, opts(Mode::Rail)),
        (Mode::Compact, 14, 16, opts(Mode::Compact)),
        (Mode::Compact, 14, 11, opts(Mode::Compact)),
        (Mode::Compact, 14, 4, opts(Mode::Compact)),
        (Mode::Compact, 14, 40, Opts { msg: Some("that card just moved · click again".into()), ..opts(Mode::Compact) }),
        (Mode::Rail, 4, 14, opts(Mode::Rail)),
        (Mode::Compact, 14, 24, toasted(Mode::Compact)),
    ];
    for (mode, w, h, o) in frames {
        let f = layout(&v, w, h, &o);
        let (plain, ansi) = render(&f);
        println!("== {mode:?} {w}x{h} (level {})\n{plain}\n{ansi}", f.agents_step);
    }
}
