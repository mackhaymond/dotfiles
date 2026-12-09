//! The compact and rail renderers: exact sizes at any width and height,
//! letters on screen, targets on the right windows, NEEDS YOU first,
//! nothing animated but a working cap's blink, and the overflow order.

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
        agent("main", 4, "@5", &main, "running", "Abby orchestrator", 300, &[("harness", "abby")]),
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
    let snap = Snapshot::parse_at(&rows.join("\n"), NOW);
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

/// Exactly `h` rows of exactly `w` cells, every target inside the row; the
/// frame asks for redraws exactly when a row blinks.
fn check_shape(f: &Frame, w: u16, h: u16, ctx: &str) {
    assert_eq!(f.rows.len(), usize::from(h), "{ctx}: rows");
    for (y, r) in f.rows.iter().enumerate() {
        assert_eq!(dwidth(&r.text()), usize::from(w), "{ctx}: row {y} {:?}", r.text());
        for (a, b, t) in &r.targets {
            assert!(a < b && *b <= w, "{ctx}: row {y} target {a}..{b} {t:?}");
        }
    }
    assert_eq!(f.spin, f.rows.iter().any(|r| r.anim), "{ctx}: spin");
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
            // Listed in NEEDS YOU only (one card: one row to three),
            // its first row standing for it.
            let ys = rows_of(&f, win);
            assert!(!ys.is_empty() && ys.len() <= 3, "{mode:?} {win}: {ys:?} {:#?}", texts(&f));
            assert!(ys.iter().all(|y| f.needs.contains(y)), "{mode:?} {win}: {ys:?}");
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
    // COMPACT: NEEDS YOU is a block on the panel, its label first.
    let f = layout(&v, 14, 40, &opts(Mode::Compact));
    assert_eq!(texts(&f)[f.needs.start], " needs you    ");
    assert_eq!(f.rows[f.needs.start].bg, Some(Ink::Pal(PANEL)));
    assert!(f.needs.clone().skip(1).all(|y| matches!(f.rows[y].bg, Some(Ink::Rgb(..)))), "its cards on their state's tint: {:#?}", texts(&f));
    // The rail: an older wait reads brighter.
    let f = layout(&v, 4, 40, &opts(Mode::Rail));
    let tint = |win: &str| match f.rows[rows_of(&f, win)[0]].bg {
        Some(Ink::Mix(_, pct)) => pct,
        other => panic!("{other:?}"),
    };
    assert!(tint("@3") > tint("@22"), "11m vs 20s");
}

#[test]
fn rows_say_state_mine_kids_and_pins() {
    let v = day();
    let f = layout(&v, 14, 60, &opts(Mode::Compact));
    let t = texts(&f);
    // (NEEDS YOU's or its space's: an agent has one row.)
    let row = |win: &str| rows_of(&f, win)[0];
    // The client's own, working: the name in every other cell, wrapped
    // between words (three lines here, with room to spare), no edge cell
    // taken from it; a solid blue cap on the FIRST row only (nothing under
    // the letter: no age, no glyph); every row on the working tint, laid
    // over its lifted surface (not the panel's, as any other card's).
    let me = row("@2");
    assert!(!t.iter().any(|r| r.contains(super::super::MINE)), "{t:#?}");
    let card: Vec<&str> = t[me..me + 3].iter().map(String::as_str).collect();
    // (The first row ends in its % cell: `?`, no report this turn.)
    assert_eq!(card, [" a Compact   ?", "   sidebar    ", "   renderer   "], "{t:#?}");
    assert_eq!(f.rows[me].segs[0].bg, Some(Ink::Pal("blue")));
    assert!(f.rows[me + 1].segs[0].bg.is_none() && f.rows[me + 2].segs[0].bg.is_none());
    let mine = f.rows[me].bg;
    assert!(super::TINTS.iter().any(|&p| mine == Some(over(Ink::Pal("blue"), p, Ink::Pal(MINE_BG)))), "{mine:?}");
    assert!(f.rows[me + 1].bg == mine && f.rows[me + 2].bg == mine);
    let other = f.rows[row("@21")].bg;
    assert!(super::TINTS.iter().any(|&p| other == Some(over(Ink::Pal("blue"), p, Ink::Pal(PANEL)))), "{other:?}");
    // Failed red, asking yellow, done green (until visited: @4, idle with
    // a fresh done turn, is a plain idle card), idle no fill at all.
    assert_eq!(f.rows[row("@22")].segs[0].bg, Some(Ink::Pal("red")));
    assert_eq!(f.rows[row("@3")].segs[0].bg, Some(Ink::Pal("yellow")));
    assert_eq!(f.rows[row("@41")].segs[0].bg, Some(Ink::Pal("green")));
    assert_eq!((f.rows[row("@4")].segs[0].bg, f.rows[row("@4")].bg), (None, Some(Ink::Pal(PANEL))), "a done turn already seen");
    assert_eq!(f.rows[row("@9")].segs[0].bg, None, "idle: the bare letter");
    // The parent: its key alone (the rail keeps its kids' count); the kids
    // no row of their own.
    assert_eq!(f.rows[row("@5")].segs[0].text.trim().chars().count(), 1, "{:?}", f.rows[row("@5")].segs[0]);
    let r = layout(&v, 4, 60, &opts(Mode::Rail));
    assert!(r.rows[rows_of(&r, "@5")[0]].text().ends_with('³'));
    for kid in ["@6", "@7", "@8"] {
        assert!(rows_of(&f, kid).is_empty(), "{kid}");
    }
    // The pinned one first, under a dim ` pinned` label, no digit.
    let pin = rows_of(&f, "@31");
    assert_eq!(f.pinned, f.agents.start..pin[pin.len() - 1] + 1, "{t:#?}");
    assert_eq!(t[f.agents.start], " pinned       ");
    assert_eq!(f.rows[f.agents.start].segs[0].fg, Ink::Pal(super::QUIET));
    assert_eq!(pin[0], f.agents.start + 1);
    assert!(pin.iter().all(|&y| !t[y].trim_end().ends_with('1')), "{t:#?}");
    // A space's header: its number in the cap column, then its name; no
    // rule glyph anywhere in the body.
    assert!(t.iter().any(|r| r == " 1 main       ") && t.iter().any(|r| r == " 2 pdf        "), "{t:#?}");
    assert!(!t[f.needs.start..f.agents.end].iter().any(|r| r.contains('─') || r.contains('━')), "{t:#?}");
    // Short names: `project/` dropped.
    assert!(t.iter().any(|r| r.contains("Sixel")) && !t.iter().any(|r| r.contains("pdfpane/")));
}

/// Nothing animates but a WORKING agent's key cap, which blinks as the full
/// layout's does: solid in the working hue in the on second, the bare
/// letter in that hue the other; its tint, its name and every other row
/// are the same in both. The frame asks for redraws while one is on screen
/// and never otherwise; the spinner's frame changes nothing (no glyph).
#[test]
fn only_a_working_cap_blinks() {
    let v = day();
    let blue = Ink::Pal(cat_hue(Cat::Working));
    assert!(super::super::blink_on(NOW as f64) && !super::super::blink_on((NOW + 1) as f64));
    for (mode, w) in [(Mode::Compact, 14u16), (Mode::Rail, 4)] {
        for h in [60u16, 30, 16] {
            let on = layout(&v, w, h, &opts(mode));
            let off = layout(&v, w, h, &Opts { now: Some((NOW + 1) as f64), ..opts(mode) });
            assert_eq!(on, layout(&v, w, h, &Opts { spin: 5, ..opts(mode) }), "the spinner frame changes nothing");
            assert!(on.spin && off.spin, "{mode:?} {h}");
            assert!(!texts(&on).iter().any(|r| r.chars().any(|c| super::super::SPIN.iter().any(|s| s.starts_with(c)))));
            let mut turned = std::collections::BTreeSet::new();
            for y in 0..usize::from(h) {
                let (a, b) = (&on.rows[y], &off.rows[y]);
                assert_eq!(a.anim, b.anim, "{mode:?} {h} row {y}");
                if !a.anim {
                    assert_eq!(a, b, "{mode:?} {h} row {y}");
                    continue;
                }
                // The cap's cell alone turns.
                let x = usize::from(mode == Mode::Rail);
                assert_eq!((a.text(), a.bg, &a.targets, &a.covers), (b.text(), b.bg, &b.targets, &b.covers), "{mode:?} {h} row {y}");
                for (i, (p, q)) in a.segs.iter().zip(&b.segs).enumerate() {
                    assert_eq!(p == q, i != x, "{mode:?} {h} row {y} seg {i}");
                }
                assert_eq!((a.segs[x].bg, b.segs[x].fg), (Some(blue), blue), "{mode:?} {h} row {y}");
                assert_ne!(b.segs[x].bg, Some(blue), "{mode:?} {h} row {y}");
                if mode == Mode::Compact {
                    assert_eq!(b.segs[x].bg, None, "the letter on the card's tint");
                }
                turned.extend(a.targets.iter().filter_map(|(_, _, t)| win_of(t)).map(str::to_string));
            }
            // Exactly the working agents shown as cards (@3 and @22 ask and
            // failed: steady; the kids fold under @5).
            let want: std::collections::BTreeSet<String> = ["@2", "@5", "@21"].into_iter().filter(|w| rows_of(&on, w).iter().any(|&y| on.rows[y].covers.len() >= 1 && on.rows[y].anim)).map(str::to_string).collect();
            assert_eq!(turned, want, "{mode:?} {h}");
            if h == 60 {
                assert_eq!(turned.len(), 3, "{mode:?}");
            }
        }
        // ⌥W armed: the armed caps, steady.
        let armed = Opts { bar: Bar { jump: true, ..usage_bar() }, ..opts(mode) };
        let f = layout(&v, w, 60, &armed);
        let anim: Vec<String> = f.rows.iter().filter(|r| r.anim).map(|r| r.text()).collect();
        assert!(!f.spin, "{mode:?} {anim:?}");
        assert_eq!(f, layout(&v, w, 60, &Opts { now: Some((NOW + 1) as f64), ..armed.clone() }), "{mode:?}");
        // Nobody working: no redraw asked, the two seconds alike.
        let rows: Vec<String> = day_rows().into_iter().filter(|r| !r.contains("running") && !r.contains("kid")).collect();
        let still = view_of_rows(rows, "@9");
        assert!(!still.needs.is_empty() && still.agents().count() > 4);
        let f = layout(&still, w, 60, &opts(mode));
        assert!(!f.spin && f.rows.iter().all(|r| !r.anim), "{mode:?}");
        assert_eq!(f, layout(&still, w, 60, &Opts { now: Some((NOW + 1) as f64), ..opts(mode) }), "{mode:?}");
        // A busy pause banner is no reason to redraw either.
        let p = Phase::Stopping { stopped: 2, n: 4, working: vec!["a".into()], held: vec![] };
        assert!(!layout(&still, w, 60, &Opts { pause: Some(p), ..opts(mode) }).spin);
    }
}

/// The windows NEEDS YOU's rows go to (a card of one row or two is one).
fn need_wins(f: &Frame) -> std::collections::BTreeSet<&str> {
    f.needs.clone().flat_map(|y| f.rows[y].targets.iter().filter_map(|(_, _, t)| win_of(t))).collect()
}

/// The GAP rows of a frame's body (under the top, between its blocks):
/// blank, on the gaps' colour, no target.
fn gap_rows(f: &Frame) -> Vec<usize> {
    let gap = |y: &usize| f.rows[*y].bg == Some(Ink::Pal(super::GAP_BG)) && f.rows[*y].text().trim().is_empty() && f.rows[*y].targets.is_empty();
    (f.status.end..f.agents.end.max(f.needs.end)).filter(gap).collect()
}

/// A compact frame's names: a row with a cap's 3 cells and a name clipped
/// with `…` (a card's, not a divider's).
fn clipped(f: &Frame) -> usize {
    let t = texts(f);
    f.needs.clone().chain(f.agents.clone()).filter(|&y| !f.rows[y].covers.is_empty() && t[y].trim_end().ends_with('…')).count()
}

/// Short of rows, roomiest first: the idle cards go to one line, then the
/// gap rows go, then the headers, then the idle agents fold, then every card is one line,
/// then rows give way to `+N`; NEEDS YOU keeps every entry until no agent
/// row is left; every agent stays shown, folded or counted. No blank row is
/// left while a card's name is clipped (the gap rows aside, while they
/// show).
#[test]
fn overflow_drops_headers_then_folds_then_counts() {
    let v = day();
    let mut seen = [false; 7];
    let mut last = 0;
    for h in (1..=60u16).rev() {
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
                0..=2 if mode == Mode::Compact => assert!(heads > 0 && folds == 0, "{ctx}"),
                0..=3 => assert!(folds == 0, "{ctx}"),
                _ => {}
            }
            if level == 3 {
                assert_eq!(heads, 0, "{ctx}");
            }
            // The gaps: there through level 1, gone at 2 (before any
            // header), and back past it only when no name is cut.
            let gaps = gap_rows(&f).len();
            if mode == Mode::Compact {
                match level {
                    0 | 1 => assert!(gaps > 0, "{ctx}"),
                    2 => assert_eq!(gaps, 0, "{ctx}"),
                    _ if gaps > 0 => assert_eq!(clipped(&f), 0, "{ctx}"),
                    _ => {}
                }
            } else {
                assert_eq!(gaps, 0, "{ctx}");
            }
            // The room is used: no blank row between the body and the dock
            // while a name is clipped, but the ONE gap above the dock while
            // the gaps show.
            let blank = (f.agents.end..f.dock.start).filter(|&y| t[y].trim().is_empty()).count();
            if mode == Mode::Compact && blank > usize::from(gaps > 0) {
                assert_eq!(clipped(&f), 0, "{ctx}");
            }
            // NEEDS YOU whole while any agent row stands.
            let agent_rows = f.agents.clone().filter(|&y| !f.rows[y].covers.is_empty()).count();
            if agent_rows > 0 {
                assert_eq!(need_wins(&f).len(), v.needs.len(), "{ctx}");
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
    assert_eq!(seen, [true; 7], "every level reached");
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
            assert!(!ys.is_empty() && ys.len() <= 3, "{mode:?} {kid} {t:#?}");
            assert!(ys.iter().all(|y| f.needs.contains(y)));
            assert!(t[ys[0]].contains('↳'), "{mode:?} {:?}", t[ys[0]]);
            seen.push(ys.iter().map(|&y| t[y].clone()).collect::<String>());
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

/// (4) The sidebar's message: COMPACT over the blank row right above the
/// dock, the dock untouched (Mack's PARKED shares its row with the space
/// caps); with no blank row, over PARKED's row, its chip kept in front (a
/// stash click only where the stash already was: the rail's own PARKED
/// row); the rail marks PARKED with `…`. Without anything parked
/// and no blank row, over the dock's last row, no stash target.
#[test]
fn the_message_shows_over_parked() {
    let msg = "that card just moved · click again";
    let said = |v: &ViewModel, w: u16, h: u16, mode: Mode| layout(v, w, h, &Opts { msg: Some(msg.into()), ..opts(mode) });
    let blank = |f: &Frame| (f.agents.end..f.dock.start).any(|y| f.rows[y].text().trim().is_empty());
    // Room: the row above the dock; the dock as without a message.
    for v in [day(), live(false)] {
        let f = said(&v, 14, 73, Mode::Compact);
        let plain = layout(&v, 14, 73, &opts(Mode::Compact));
        check_shape(&f, 14, 73, "msg");
        let y = f.dock.start - 1;
        assert!(f.rows[y].text().starts_with("that card"), "{:?}", f.rows[y].text());
        assert!(f.rows[y].targets.is_empty());
        assert_eq!((f.said, plain.said), (Some(y), None), "the row it covers");
        assert_eq!(f.rows[f.dock.clone()], plain.rows[plain.dock.clone()], "the dock untouched");
    }
    // No blank row: over PARKED's row.
    let v = day();
    let h = (5..40u16).rev().find(|&h| !blank(&layout(&v, 14, h, &opts(Mode::Compact)))).expect("a full frame");
    let f = said(&v, 14, h, Mode::Compact);
    let y = f.parked.start;
    let t = f.rows[y].text();
    assert!(t.starts_with(" P1 that card"), "{t:?}");
    assert_eq!(f.said, Some(y));
    check_shape(&f, 14, h, "msg");
    // The chip is a stash click only on cells that were the stash before
    // the message: never over a space cap ("click again" lands there).
    let plain = layout(&v, 14, h, &opts(Mode::Compact));
    for x in 0..14u16 {
        let (now, was) = (f.target(x, y as u16), plain.target(x, y as u16));
        assert!(now.is_none() || (now == Some(&Target::Stash) && was == now), "x {x}: {now:?} over {was:?}");
    }
    assert_eq!(f.target(8, y as u16), None, "the words are not the stash");
    let r = said(&v, 4, 40, Mode::Rail);
    let y = r.parked.start;
    assert_eq!(r.rows[y].text(), "…P1 ");
    assert_eq!(r.target(0, y as u16), None);
    assert_eq!(r.target(2, y as u16), Some(&Target::Stash));
    let mut none = v.clone();
    none.parked.clear();
    let h = (5..40u16).rev().find(|&h| !blank(&layout(&none, 14, h, &opts(Mode::Compact)))).expect("a full frame");
    let f = said(&none, 14, h, Mode::Compact);
    let y = f.dock.end - 1;
    assert!(f.parked.is_empty() && f.rows[y].text().starts_with("that card"), "{:?}", f.rows[y].text());
    assert!(!f.rows[y].targets.iter().any(|(_, _, t)| *t == Target::Stash));
    assert_eq!(f.said, Some(y), "the dock's last row, covered (the click guard keeps its chips' times)");
    let r = said(&none, 4, 40, Mode::Rail);
    assert_eq!(r.rows[r.dock.end - 1].text(), "tha…");
}

/// A toast (or a message) covers ONE row; nothing beneath moves: every
/// other row has the same text, targets and covers with and without it,
/// at every height, both modes (review round 1: a toast arriving shifted
/// the cards under a pointer about to park one).
#[test]
fn a_toast_moves_nothing() {
    let toast = Toast { seq: 1, at_ms: NOW * 1000, kind: Kind::Ok, ttl: 5.0, client: String::new(), text: "parked it".into(), title: None, action: None };
    for v in [day(), live(false), live(true)] {
        for (mode, w) in [(Mode::Compact, 14u16), (Mode::Rail, 4)] {
            for h in 2..=60u16 {
                let plain = layout(&v, w, h, &opts(mode));
                let o = Opts { bar: Bar { toasts: vec![toast.clone()], ..usage_bar() }, ..opts(mode) };
                let f = layout(&v, w, h, &o);
                assert_eq!(f.toast.len(), 1, "{mode:?} {h}");
                assert_eq!(f.agents_step, plain.agents_step, "{mode:?} {h}");
                for y in 0..usize::from(h) {
                    assert_eq!(f.rows[y].covers, plain.rows[y].covers, "{mode:?} {h} row {y}");
                    if !f.toast.contains(&y) {
                        assert_eq!(f.rows[y], plain.rows[y], "{mode:?} {h} row {y}");
                    }
                }
            }
        }
    }
}

/// Nothing in a COMPACT frame says how long, and state has no glyph: no
/// wait or age (`2h`, `55s`, `12m`, however old), no `✓ ✕ ⏸ ◐ ◉` token, no
/// kid count on a cap; under a card's letter the cap column is blank. Any
/// height, armed or not.
#[test]
fn compact_shows_no_time_and_no_token() {
    let mut old = live_rows(true);
    for (i, st) in ["running", "needs-input", "failed", "done"].iter().enumerate() {
        let since = since(100 * 86_400, st);
        let set = [("state", *st), ("summary", "Ancient history of the thing"), ("since", since.as_str()), ("kind", "claude"), ("space_index", "1"), ("space_color", "#b4befe")];
        old.push(row("main", 50 + i as u32, &format!("@6{i}"), &set));
    }
    let timed = |cells: &str| {
        let c = cells.trim();
        let (num, unit) = c.split_at(c.len().saturating_sub(1));
        !num.is_empty() && num.chars().all(|ch| ch.is_ascii_digit()) && matches!(unit, "s" | "m" | "h" | "d" | "w")
    };
    let jump = Opts { bar: Bar { jump: true, ..usage_bar() }, ..opts(Mode::Compact) };
    for v in [day(), live(true), live(false), view_of_rows(old, "@30")] {
        for o in [opts(Mode::Compact), jump.clone()] {
            for h in 1..=80u16 {
                let f = layout(&v, 14, h, &o);
                let t = texts(&f);
                for y in f.needs.start..f.agents.end {
                    let cap: String = t[y].chars().take(3).collect();
                    assert!(!timed(&cap), "{h} row {y}: {:?}", t[y]);
                    assert!(!t[y].chars().any(|c| "✓✕⏸◐◉⁰¹²³⁴⁵⁶⁷⁸⁹⁺".contains(c)), "{h} row {y}: {:?}", t[y]);
                    // A card's rows after its first: nothing under the letter.
                    let go = |y: usize| f.rows[y].targets.iter().find_map(|(_, _, t)| win_of(t).filter(|_| matches!(t, Target::Go { .. })));
                    if y > 0 && f.rows[y].covers.is_empty() && go(y).is_some() && go(y) == go(y - 1) {
                        assert_eq!(cap, "   ", "{h} row {y}: {:?}", t[y]);
                    }
                }
            }
        }
    }
}

/// STATE is the card's colour: every row of an active card (NEEDS YOU's
/// too) sits on one tint of its state's colour, full width, with the solid
/// cap on its first row only; a short name is ONE row (no row kept for a
/// token); two cards of one state in a row take the two strengths.
#[test]
fn an_active_card_is_its_states_tint() {
    let tint_of = |bg: Option<Ink>, hue: &'static str| super::TINTS.iter().position(|&p| bg == Some(over(Ink::Pal(hue), p, Ink::Pal(PANEL))));
    // Two asking (NEEDS YOU: l, g), then main's working ones, three in a row.
    let mut rows = live_rows(true);
    for i in 0..2u32 {
        let since = since(60, "running");
        let set = [("state", "running"), ("summary", "Busy"), ("since", since.as_str()), ("kind", "claude"), ("space_index", "1"), ("space_color", "#b4befe")];
        rows.push(row("main", 50 + i, &format!("@6{i}"), &set));
    }
    let v = view_of_rows(rows, "@30");
    for h in [73u16, 40, 30, 22, 16] {
        let f = layout(&v, 14, h, &opts(Mode::Compact));
        let t = texts(&f);
        let mut last: Option<(usize, &str)> = None;
        for (win, hue) in [("@21", "yellow"), ("@6", "yellow"), ("@7", "blue"), ("@60", "blue"), ("@61", "blue"), ("@33", "blue")] {
            let ys = rows_of(&f, win);
            if ys.is_empty() {
                last = None;
                continue;
            }
            let strength = tint_of(f.rows[ys[0]].bg, hue);
            assert!(strength.is_some(), "{h} {win}: {:?} {t:#?}", f.rows[ys[0]].bg);
            assert!(ys.iter().all(|&y| f.rows[y].bg == f.rows[ys[0]].bg), "{h} {win}: one tint down its rows");
            assert!(ys.windows(2).all(|p| p[1] == p[0] + 1), "{h} {win}");
            assert_eq!(f.rows[ys[0]].segs[0].bg, Some(Ink::Pal(hue)), "{h} {win}: the solid cap");
            assert!(ys[1..].iter().all(|&y| f.rows[y].segs.iter().all(|s| s.bg.is_none()) && t[y].starts_with("   ")), "{h} {win}: {t:#?}");
            // Next to the card before it (whatever its state): the other strength.
            if let Some((y, _)) = last.filter(|(y, _)| y + 1 == ys[0]) {
                assert_ne!(f.rows[y].bg, f.rows[ys[0]].bg, "{h} {win}: {t:#?}");
            }
            if let Some((y, was)) = last.filter(|(y, was)| y + 1 == ys[0] && *was == hue) {
                assert_ne!(tint_of(f.rows[y].bg, was), strength, "{h} {win}: {t:#?}");
            }
            last = Some((ys[ys.len() - 1], hue));
        }
        if h == 73 {
            // A short name: one row, working or asking.
            assert_eq!((rows_of(&f, "@60").len(), rows_of(&f, "@61").len()), (1, 1), "{t:#?}");
            // (Its % cell at the right end: `?`, no report this turn.)
            assert_eq!(t[rows_of(&f, "@60")[0]], " ; Busy      ?".replace(';', &t[rows_of(&f, "@60")[0]].chars().nth(1).unwrap().to_string()));
        }
    }
    // An idle card has none, a fresh done turn he has seen (@12) or not;
    // the rail tints no card this way.
    let f = layout(&v, 14, 73, &opts(Mode::Compact));
    for win in ["@11", "@12"] {
        assert!(rows_of(&f, win).iter().all(|&y| f.rows[y].bg == Some(Ink::Pal(PANEL))), "{win}");
    }
    let r = layout(&v, 4, 73, &opts(Mode::Rail));
    assert!(r.agents.clone().all(|y| !matches!(r.rows[y].bg, Some(Ink::Rgb(..)))));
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
    let need_rows = |f: &Frame| need_wins(f).len();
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
    let folded = |f: &Frame| f.agents.clone().any(|y| f.rows[y].text().starts_with('○'));
    let f = (1..40u16).rev().map(|h| layout(&v, 14, h, &opts(Mode::Compact))).find(folded).expect("a folded frame");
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

/// Mack's live tmux (2026-12-03, the render he called BAD): 4 pinned idle
/// agents with long names; main: u idle, t working; lost-and-found: k
/// idle, o done just now, shells j f e; school-sync: x idle; config-tmux: d
/// idle with a kid, a working; cua-notch: its home alone; 7 parked. The
/// client on config-tmux's home. `asks`: u and x asking (4m, 2h).
fn live_rows(asks: bool) -> Vec<String> {
    let sp = |i: &'static str, c: &'static str| [("space_index", i), ("space_color", c)];
    let main = sp("1", "#b4befe");
    let lost = sp("2", "#94e2d5");
    let school = sp("3", "#f5c2e7");
    let config = sp("4", "#fab387");
    let cua = sp("5", "#a6e3a1");
    let agent = |sess: &str, i: u32, id: &str, sp: &[(&str, &str)], st: &str, title: &str, ago: i64, more: &[(&str, &str)]| {
        let since = since(ago, st);
        let mut set: Vec<(&str, &str)> = vec![("state", st), ("summary", title), ("since", &since), ("kind", "claude")];
        set.extend_from_slice(sp);
        set.extend_from_slice(more);
        row(sess, i, id, &set)
    };
    let home = |sess: &str, id: &str, sp: &[(&str, &str)]| {
        let mut set: Vec<(&str, &str)> = vec![("home", "1")];
        set.extend_from_slice(sp);
        row(sess, 0, id, &set)
    };
    let shell = |sess: &str, i: u32, id: &str, sp: &[(&str, &str)], cmd: &str| {
        let mut set: Vec<(&str, &str)> = vec![("path", "/x/lost-and-found")];
        set.extend_from_slice(sp);
        row(sess, i, id, &set).replacen("zsh", cmd, 1)
    };
    let ask = |st: &'static str| if asks { "needs-input" } else { st };
    let mut rows = vec![
        home("main", "@1", &main),
        agent("main", 1, "@2", &main, "idle", "CCI Hartree Interview", 2 * 86400, &[("pinned", "100"), ("pin_key", "1")]),
        agent("main", 2, "@3", &main, "idle", "class planning", 19 * 3600, &[("pinned", "101"), ("pin_key", "2")]),
        agent("main", 3, "@4", &main, "idle", "Fall 2026 Mentorship", 4 * 86400, &[("pinned", "102"), ("pin_key", "3")]),
        agent("main", 4, "@5", &main, "idle", "Internal social calendar", 23 * 3600, &[("pinned", "103"), ("pin_key", "4")]),
        agent("main", 5, "@6", &main, ask("idle"), "In-Unit Laundry", if asks { 240 } else { 13 * 3600 }, &[]),
        agent("main", 6, "@7", &main, "running", "Neovim Typst Preview", 55, &[]),
        home("lost-and-found", "@10", &lost),
        agent("lost-and-found", 1, "@11", &lost, "idle", "Week one tasks", 3 * 3600, &[]),
        agent("lost-and-found", 2, "@12", &lost, "idle", "AI Disclosure Strategy", 180, &[("detail_kind", "done"), ("detail", "Compiles clean.")]),
        shell("lost-and-found", 3, "@13", &lost, "nvim"),
        shell("lost-and-found", 4, "@14", &lost, "typst"),
        shell("lost-and-found", 5, "@15", &lost, "nvim"),
        home("school-sync", "@20", &school),
        agent("school-sync", 1, "@21", &school, ask("idle"), "Todoist CS35L", if asks { 7200 } else { 3600 }, &[]),
        home("config-tmux", "@30", &config),
        agent("config-tmux", 1, "@31", &config, "idle", "Cua-notch task removal", 3600, &[]),
        agent("config-tmux", 2, "@32", &config, "idle", "Notch kid", 3600, &[("child", "@31")]),
        agent("config-tmux", 3, "@33", &config, "running", "Subagent hand-back", 720, &[]),
        home("cua-notch", "@40", &cua),
    ];
    for i in 0..7u32 {
        rows.push(row("stash", i, &format!("@9{i:02}"), &[("summary", "x"), ("stash_label", "Parked"), ("stash_ts", "5")]));
    }
    rows
}

fn live(asks: bool) -> ViewModel {
    view_of_rows(live_rows(asks), "@30")
}

/// The live fixture at Mack's 14 columns: every name whole at his real
/// height (73); at 34 the blocks keep their gaps and the idle names give
/// way first (the ladder's order), so a name is clipped only when no row
/// is left blank but the one gap above the dock.
#[test]
fn the_live_names_read_whole() {
    for asks in [false, true] {
        let v = live(asks);
        for h in [34u16, 73] {
            let f = layout(&v, 14, h, &opts(Mode::Compact));
            let t = texts(&f);
            let blank = (f.agents.end..f.dock.start).filter(|&y| t[y].trim().is_empty()).count();
            assert!(clipped(&f) == 0 || blank <= usize::from(f.agents_step < 2), "{asks} {h}: {t:#?}");
            if f.agents_step > 0 {
                assert!(h == 34 && !gap_rows(&f).is_empty(), "{asks} {h}: {t:#?}");
                continue;
            }
            assert_eq!(clipped(&f), 0, "{asks} {h}: {t:#?}");
            // Every card's name is on screen, whole, across its rows.
            let all = v.spaces.iter().flat_map(|s| s.agents.iter()).chain(v.pinned.iter()).filter(|a| a.child_of.is_none());
            for a in all {
                let ys = rows_of(&f, &a.window_id);
                let text: String = ys.iter().map(|&y| t[y].chars().skip(3).collect::<String>().trim().to_string() + " ").collect();
                let words = short_title(a);
                for word in words.split(' ') {
                    assert!(text.contains(word) || text.replace(' ', "").contains(&words.replace(' ', "")), "{asks} {h} {}: {words:?} in {text:?}", a.window_id);
                }
            }
            // One dock row: the 5 spaces and PARKED.
            assert_eq!(f.dock.len(), 1, "{t:#?}");
            assert_eq!(t[f.dock.start], " 1 2 3 4 5  P7", "{t:#?}");
        }
    }
}

/// Wide, CJK and emoji names (and a space-less run longer than a line),
/// asking and idle, wrap and clip to exact sizes at every width and height,
/// both modes, armed and not, with a toast.
#[test]
fn wide_names_fit_any_size() {
    let mut rows = live_rows(true);
    let names = ["日本語のタスク管理とレビューの話", "🚀 Launch 🎉 party 🧑‍🚀 planning", "Supercalifragilisticexpialidocious", "a b c d e f g h i j k l m n", "é̂ combining ﬁ ligature 한국어"];
    for (i, n) in names.iter().enumerate() {
        let st = if i % 2 == 0 { "needs-input" } else { "idle" };
        let since = since(300, st);
        let set = [("state", st), ("summary", *n), ("since", since.as_str()), ("kind", "claude"), ("space_index", "1"), ("space_color", "#b4befe")];
        rows.push(row("main", 40 + i as u32, &format!("@5{i}"), &set));
    }
    let v = view_of_rows(rows, "@30");
    let toast = Toast { seq: 1, at_ms: NOW * 1000, kind: Kind::Ok, ttl: 5.0, client: String::new(), text: "日本語 🚀".into(), title: None, action: None };
    for mode in [Mode::Compact, Mode::Rail] {
        let jump = Opts { bar: Bar { jump: true, toasts: vec![toast.clone()], ..usage_bar() }, ..opts(mode) };
        for o in [opts(mode), jump] {
            for w in 0..=40u16 {
                for h in 0..=80u16 {
                    check_shape(&layout(&v, w, h, &o), w, h, &format!("wide {mode:?} {w}x{h}"));
                }
            }
        }
    }
}

/// A name in two lines breaks at the LAST break that leaves the rest whole
/// on line two: line one as full as it gets. A hyphen is a break, but no
/// better than a later space: `Cua-notch task` / `removal` at 22 to 24
/// columns, never `Cua-` / `notch task removal`.
#[test]
fn a_two_line_name_fills_its_first_line() {
    // (The rooms a card has at 22, 23 and 24 columns: past its 3-cell cap.)
    for r in [19, 20, 21] {
        let (l, rough) = wrap2("Cua-notch task removal", r, r);
        assert_eq!(l, vec!["Cua-notch task".to_string(), "removal".to_string()], "{r}");
        assert!(!rough, "{r}");
    }
    // A hyphen still breaks where it fills line one best.
    assert_eq!(wrap2("tmux-pty-mcp sweep", 10, 10).0, vec!["tmux-pty-".to_string(), "mcp sweep".to_string()]);
    // A rest too long for line two: the break that shows the most still
    // wins (a dropped space counts as shown).
    assert_eq!(wrap2("Tmux agent sidebar overhaul", 12, 12).0, vec!["Tmux agent".to_string(), "sidebar ove…".to_string()]);
    // On a card at 22, 23 and 24 columns.
    let since = since(300, "running");
    let set = [("state", "running"), ("summary", "cua-notch/Cua-notch task removal"), ("since", since.as_str()), ("kind", "claude"), ("space_index", "1")];
    let rows = vec![row("main", 0, "@1", &[("home", "1"), ("space_index", "1")]), row("main", 1, "@2", &set)];
    let v = view_of_rows(rows, "@2");
    for w in [22u16, 23, 24] {
        let f = layout(&v, w, 40, &opts(Mode::Compact));
        let t = texts(&f);
        let ys = rows_of(&f, "@2");
        // (Less the `?` its % cell says without a report.)
        let lines: Vec<String> = ys.iter().map(|&y| t[y].chars().skip(3).collect::<String>().trim_end().trim_end_matches('?').trim().to_string()).collect();
        assert_eq!(lines, vec!["Cua-notch task".to_string(), "removal".to_string()], "{w}: {t:#?}");
    }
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
    // 14x18 with and without a toast: one row differs.
    for v in [day(), live(false)] {
        let plain = layout(&v, 14, 18, &opts(Mode::Compact));
        let o = Opts { bar: Bar { toasts: vec![toast.clone()], ..usage_bar() }, ..opts(Mode::Compact) };
        let f = layout(&v, 14, 18, &o);
        for (name, f) in [("no toast", &plain), ("toast", &f)] {
            println!("== 14x18 {name} (level {})\n{}", f.agents_step, render(f).0);
        }
    }
    // Mack's live day, and with two agents asking.
    for asks in [false, true] {
        let v = live(asks);
        for (mode, w, h) in [(Mode::Compact, 14, 34), (Mode::Compact, 14, 73), (Mode::Compact, 14, 20), (Mode::Compact, 14, 12), (Mode::Rail, 4, 34)] {
            let f = layout(&v, w, h, &opts(mode));
            let (plain, ansi) = render(&f);
            println!("== live asks={asks} {mode:?} {w}x{h} (level {})\n{plain}\n{ansi}", f.agents_step);
        }
    }
}

// ---------------------------------------------------------------- blocks, gaps, quiet idle

/// The body's blocks: the runs of rows between its gap rows.
fn blocks_of(f: &Frame) -> Vec<std::ops::Range<usize>> {
    let (gaps, end) = (gap_rows(f), f.agents.end.max(f.needs.end));
    let (mut out, mut at) = (Vec::new(), None);
    for y in f.status.end..end {
        match (gaps.contains(&y), at) {
            (true, Some(a)) => {
                out.push(a..y);
                at = None;
            }
            (false, None) => at = Some(y),
            _ => {}
        }
    }
    out.extend(at.map(|a| a..end));
    out
}

/// A space's header rows (its name's one or two): the whole row goes to it.
fn head_rows(f: &Frame, space: &str) -> Vec<usize> {
    f.agents.clone().filter(|&y| f.rows[y].targets.as_slice() == [(0, f.width, Target::Session(space.into()))]).collect()
}

/// With room (level 0), NEEDS YOU, PINNED and each space are blocks on the
/// panel, each under its header, exactly ONE blank row on the terminal's
/// colour between two (and under the usage row, and above the dock); the
/// usage row and the dock sit on that colour too.
#[test]
fn blocks_sit_apart_on_one_gap_row() {
    let term = Some(Ink::Pal(TERM_BG));
    let day_heads = [" needs you    ", " pinned       ", " 1 main       ", " 2 pdf        ", " 3 notes      ", " 4 errands    "];
    let asks_heads = [" needs you    ", " pinned       ", " 1 main       ", " 2 lost-and-  ", " 3 school-sync", " 4 config-tmux"];
    for (v, h, heads) in [(day(), 60u16, &day_heads[..]), (live(true), 73, &asks_heads[..]), (live(false), 73, &asks_heads[1..])] {
        let f = layout(&v, 14, h, &opts(Mode::Compact));
        let t = texts(&f);
        assert_eq!(f.agents_step, 0, "{t:#?}");
        assert!(f.status.clone().chain(f.dock.clone()).all(|y| f.rows[y].bg == term), "the usage row and the dock: {t:#?}");
        let (gaps, blocks) = (gap_rows(&f), blocks_of(&f));
        assert_eq!(blocks.iter().map(|b| t[b.start].as_str()).collect::<Vec<_>>(), heads, "{t:#?}");
        // One gap under the top, one between two blocks, never two together.
        assert_eq!(gaps.len(), blocks.len(), "{t:#?}");
        assert_eq!((gaps[0], blocks[0].start), (f.status.end, f.status.end + 1), "{t:#?}");
        for pair in blocks.windows(2) {
            assert_eq!(pair[1].start, pair[0].end + 1, "{t:#?}");
            assert!(gaps.contains(&pair[0].end), "{t:#?}");
        }
        // NEEDS YOU is its own block (the gap is between the two sections).
        if !f.needs.is_empty() {
            assert_eq!((blocks[0].clone(), f.agents.start), (f.needs.clone(), f.needs.end + 1), "{t:#?}");
        }
        // Every block row on the panel (the client's own card lifted; an
        // active card on its state's tint).
        for y in blocks.iter().flat_map(|b| b.clone()) {
            let active = matches!(f.rows[y].bg, Some(Ink::Rgb(..))) && f.rows[y].targets.iter().any(|(_, _, t)| matches!(t, Target::Go { .. }));
            assert!(active || [Some(Ink::Pal(PANEL)), Some(Ink::Pal(MINE_BG))].contains(&f.rows[y].bg), "row {y} {:?} {:?}", t[y], f.rows[y].bg);
        }
        // A gap clicks nothing; the rows left above the dock are gaps too.
        assert!(gaps.iter().all(|&y| f.target(3, y as u16).is_none()));
        assert!(f.agents.end < f.dock.start && (f.agents.end..f.dock.start).all(|y| f.rows[y].bg == term && t[y].trim().is_empty()), "{t:#?}");
    }
    // The rail has no gap rows and no panel.
    let r = layout(&day(), 4, 60, &opts(Mode::Rail));
    assert!(gap_rows(&r).is_empty() && !r.rows.iter().any(|row| row.bg == Some(Ink::Pal(PANEL)) && !row.covers.is_empty()));
}

/// The ladder's order: (a) the idle cards (and a long space name) go to one
/// line with every gap still there; (b) the gap rows go, every header
/// still there; (c) the headers go.
#[test]
fn the_gaps_go_second() {
    for v in [day(), live(true), live(false)] {
        let at = |level: u8| (1..=90u16).rev().map(|h| layout(&v, 14, h, &opts(Mode::Compact))).find(|f| f.agents_step == level).expect("the level");
        let heads = |f: &Frame| {
            let t = texts(f);
            let spaces: std::collections::BTreeSet<String> =
                f.agents.clone().filter_map(|y| match f.rows[y].targets.as_slice() { [(0, 14, Target::Session(s))] => Some(s.clone()), _ => None }).collect();
            spaces.len() + t.iter().filter(|r| r.trim_end() == " pinned" || r.trim_end() == " needs you").count()
        };
        let (f0, f1, f2, f3) = (at(0), at(1), at(2), at(3));
        // (a): a name is cut (a card's, or a space's) while no gap is.
        let t1 = texts(&f1);
        let cut = clipped(&f1) + f1.agents.clone().filter(|&y| t1[y].ends_with('…') && matches!(f1.rows[y].targets.as_slice(), [(0, 14, Target::Session(_))])).count();
        assert!(cut > 0, "{t1:#?}");
        assert!(!gap_rows(&f0).is_empty() && gap_rows(&f1).len() == gap_rows(&f0).len(), "{t1:#?}");
        assert_eq!(heads(&f1), heads(&f0), "{t1:#?}");
        // (b): no gap row, every header.
        assert!(gap_rows(&f2).is_empty(), "{:#?}", texts(&f2));
        assert_eq!(heads(&f2), heads(&f0), "{:#?}", texts(&f2));
        // (c): no header.
        assert_eq!(heads(&f3), 0, "{:#?}", texts(&f3));
    }
}

/// Colour only where something happens: a working, asking, failed or done
/// (not yet visited: @41) card has a solid cap, its rows tinted, and a bold
/// name; an IDLE one (pinned too; @4, whose done turn was seen) no fill and no tint, its letter and name plain in a quiet ink on
/// the panel. The client's own idle agent: its card lifted, still no fill.
#[test]
fn idle_cards_have_no_cap_fill() {
    let v = day();
    let f = layout(&v, 14, 60, &opts(Mode::Compact));
    let quiet = Ink::Pal(super::IDLE_INK);
    let states = [("@9", None), ("@10", None), ("@31", None), ("@32", None), ("@2", Some("blue")), ("@21", Some("blue")), ("@5", Some("blue")),
        ("@3", Some("yellow")), ("@22", Some("red")), ("@41", Some("green")), ("@4", None)];
    for (win, hue) in states {
        let ys = rows_of(&f, win);
        assert!(!ys.is_empty(), "{win}");
        let name = &f.rows[ys[0]].segs[1];
        match hue {
            None => {
                for &y in &ys {
                    assert_eq!(f.rows[y].bg, Some(Ink::Pal(PANEL)), "{win}");
                    assert!(f.rows[y].segs.iter().all(|s| s.bg.is_none() && !s.bold), "{win}: {:?}", f.rows[y].segs);
                }
                assert_eq!((f.rows[ys[0]].segs[0].fg, name.fg), (quiet, quiet), "{win}");
            }
            Some(h) => {
                assert!(f.rows[ys[0]].segs[0].bg == Some(Ink::Pal(h)) && dwidth(&f.rows[ys[0]].segs[0].text) == 3, "{win}");
                assert!(ys.iter().all(|&y| matches!(f.rows[y].bg, Some(Ink::Rgb(..)))), "{win}: its tint");
                assert_eq!((name.fg, name.bold), (Ink::Pal("text"), true), "{win}");
            }
        }
    }
    // The shells' caps: bare letters too.
    let y = texts(&f).iter().position(|r| r.starts_with('❯')).unwrap();
    assert!(f.rows[y].bg == Some(Ink::Pal(PANEL)) && f.rows[y].segs.iter().all(|s| s.bg.is_none()), "{:?}", f.rows[y].segs);
    // The client's own, idle: lifted, its letter bare.
    let v = view_of(Vec::new(), "@9");
    let f = layout(&v, 14, 60, &opts(Mode::Compact));
    let y = rows_of(&f, "@9")[0];
    assert_eq!((f.rows[y].bg, f.rows[y].segs[0].bg), (Some(Ink::Pal(MINE_BG)), None));
    // Folded: bare letters after the `○`.
    let fold = (1..60u16).rev().map(|h| layout(&day(), 14, h, &opts(Mode::Compact))).find_map(|f| {
        let y = f.agents.clone().find(|&y| f.rows[y].text().starts_with('○'))?;
        Some(f.rows[y].clone())
    });
    let fold = fold.expect("a fold row");
    assert!(fold.bg == Some(Ink::Pal(PANEL)) && fold.segs.iter().all(|s| s.bg.is_none()), "{:?}", fold.segs);
}

/// The client's own space is marked by its header's number: a SOLID cap in
/// the space's colour with dark ink, as its dock cap (red while the prefix
/// is armed); any other space's number is bold in its colour, no fill.
/// Names in bold `text`.
#[test]
fn the_clients_space_header_cap_is_solid() {
    let v = day();
    let f = layout(&v, 14, 60, &opts(Mode::Compact));
    let (main, pdf) = (head_rows(&f, "main")[0], head_rows(&f, "pdf")[0]);
    let cap = &f.rows[main].segs[0];
    let dock = f.rows[f.spaces.start].segs.iter().find(|s| s.text == " 1").expect("main's dock cap");
    assert_eq!(cap.text, " 1 ");
    assert!(cap.bg.is_some() && cap.bold && (cap.fg, cap.bg) == (dock.fg, dock.bg), "{cap:?} {dock:?}");
    let other = &f.rows[pdf].segs[0];
    assert_eq!((other.text.as_str(), other.bg, other.bold), (" 2 ", None, true));
    assert_ne!(other.fg, Ink::Pal("text"), "its number in its colour");
    for y in [main, pdf] {
        let name = &f.rows[y].segs[1];
        assert_eq!((name.fg, name.bold, f.rows[y].bg), (Ink::Pal("text"), true, Some(Ink::Pal(PANEL))), "{name:?}");
    }
    // The client elsewhere: that space's cap instead.
    let f = layout(&view_of(Vec::new(), "@21"), 14, 60, &opts(Mode::Compact));
    assert!(f.rows[head_rows(&f, "pdf")[0]].segs[0].bg.is_some() && f.rows[head_rows(&f, "main")[0]].segs[0].bg.is_none());
    // The prefix armed: red, like the dock's.
    let f = layout(&v, 14, 60, &Opts { bar: Bar { prefix: true, ..usage_bar() }, ..opts(Mode::Compact) });
    assert_eq!(f.rows[head_rows(&f, "main")[0]].segs[0].bg, Some(Ink::Pal("red")));
}

/// A space name too long for its cells wraps onto a second header row (at
/// a hyphen, the rest under the name; both rows go to the space) while
/// rows allow, then is one row clipped with `…`; a name too long for two
/// rows is clipped on the second.
#[test]
fn a_long_space_name_wraps_then_clips() {
    let v = live(false);
    let head = |f: &Frame| head_rows(f, "lost-and-found").into_iter().map(|y| f.rows[y].text()).collect::<Vec<_>>();
    let (two, one) = (vec![" 2 lost-and-  ".to_string(), "   found      ".to_string()], vec![" 2 lost-and-f…".to_string()]);
    let mut seen = std::collections::BTreeSet::new();
    for h in (10..=73u16).rev() {
        let f = layout(&v, 14, h, &opts(Mode::Compact));
        let got = head(&f);
        if f.agents_step == 0 {
            assert_eq!(got, two, "{h}: {:#?}", texts(&f));
        }
        assert!(got.is_empty() || got == two || got == one, "{h}: {got:?}");
        seen.insert((f.agents_step, got));
    }
    assert!(seen.contains(&(0, two.clone())) && seen.iter().any(|(l, g)| *l > 0 && *g == one) && seen.iter().any(|(_, g)| g.is_empty()), "{seen:?}");
    // The wrapped rows sit one after the other.
    let f = layout(&v, 14, 73, &opts(Mode::Compact));
    let ys = head_rows(&f, "lost-and-found");
    assert_eq!(ys.len(), 2);
    assert_eq!(ys[1], ys[0] + 1);
    // Too long for two rows: the second clipped.
    let mut rows = day_rows();
    let sp = [("space_index", "5"), ("space_color", "#a6e3a1")];
    let long = "long-space-name-that-never-ends";
    rows.push(row(long, 0, "@50", &[("home", "1"), sp[0], sp[1]]));
    let since = since(5000, "idle");
    rows.push(row(long, 1, "@51", &[("state", "idle"), ("summary", "X"), ("since", &since), ("kind", "claude"), sp[0], sp[1]]));
    let f = layout(&view_of_rows(rows, "@2"), 14, 70, &opts(Mode::Compact));
    let got: Vec<String> = head_rows(&f, long).into_iter().map(|y| f.rows[y].text()).collect();
    assert_eq!(got, [" 5 long-space-", "   name-that-…"], "{:#?}", texts(&f));
}

/// BACK FROM A SNOOZE in compact's idiom (the state is the row's colour): an
/// otherwise idle card goes active in PEACH (the cap solid, every row on a
/// peach tint, the name bold), a marked shell's cap solid peach; a louder
/// state keeps its own colour. A marked agent never folds into a `○` row
/// (its idle neighbours do), at any height; the rail's cap and shell too.
#[test]
fn back_from_a_snooze_is_peach() {
    let notes = [("space_index", "3"), ("space_color", "#f5c2e7")];
    let woke = (NOW - 240).to_string();
    let idle = since(5000, "idle");
    let busy = since(50, "running");
    let mut extra = Vec::new();
    for (i, id, title) in [(4, "@34", "Woke up"), (5, "@35", "Another idle")] {
        let mut set = vec![("state", "idle"), ("summary", title), ("since", idle.as_str()), ("kind", "claude"), notes[0], notes[1]];
        if id == "@34" {
            set.push(("snooze_back", woke.as_str()));
        }
        extra.push(row("notes", i, id, &set));
    }
    extra.push(row("notes", 6, "@36", &[("state", "running"), ("summary", "Woke busy"), ("since", &busy), ("kind", "claude"),
        ("snooze_back", &woke), notes[0], notes[1]]));
    extra.push(row("notes", 7, "@37", &[("path", "/x/woke"), ("snooze_back", &woke), notes[0], notes[1]]));
    let v = view_of(extra, "@2");
    let f = layout(&v, 14, 70, &opts(Mode::Compact));
    let t = texts(&f);
    let y = rows_of(&f, "@34")[0];
    assert_eq!(f.rows[y].segs[0].bg, Some(Ink::Pal(BACK_HUE)), "a solid peach cap: {t:#?}");
    let tint = f.rows[y].bg;
    assert!(super::TINTS.iter().any(|&p| tint == Some(over(Ink::Pal(BACK_HUE), p, Ink::Pal(PANEL)))), "{tint:?}");
    assert!(f.rows[y].segs.iter().any(|s| s.bold && s.text.contains("Woke")), "{:?}", f.rows[y].segs);
    // Working and marked: working blue (the cap blinks: its tint says it).
    let y = rows_of(&f, "@36")[0];
    assert!(super::TINTS.iter().any(|&p| f.rows[y].bg == Some(over(Ink::Pal("blue"), p, Ink::Pal(PANEL)))), "{:?}", f.rows[y].bg);
    // Unmarked idle: no fill.
    let y = rows_of(&f, "@35")[0];
    assert_eq!(f.rows[y].bg, Some(Ink::Pal(PANEL)), "{t:#?}");
    // The marked shell's cap solid peach; the others bare.
    let y = rows_of(&f, "@37")[0];
    let (x0, x1, _) = f.rows[y].targets.iter().find(|(_, _, tg)| win_of(tg) == Some("@37")).unwrap().clone();
    let mut x = 0;
    let cap = f.rows[y].segs.iter().find(|s| {
        let at = x;
        x += dwidth(&s.text);
        at == usize::from(x0) && x == usize::from(x1)
    });
    assert_eq!(cap.map(|s| s.bg), Some(Some(Ink::Pal(BACK_HUE))), "{:?}", f.rows[y].segs);
    // Never folded, at any height; its neighbours fold.
    let mut folded = false;
    for h in 6..70u16 {
        let f = layout(&v, 14, h, &opts(Mode::Compact));
        for r in &f.rows {
            if r.text().starts_with('○') {
                folded |= r.covers.iter().any(|c| c.1 == "@35");
                assert!(!r.covers.iter().any(|c| c.1 == "@34"), "14x{h}: {:#?}", texts(&f));
            }
        }
    }
    assert!(folded, "the unmarked idle agent folds somewhere");
    // The rail: the marked cap solid peach too.
    let f = layout(&v, 4, 70, &opts(Mode::Rail));
    let y = rows_of(&f, "@34")[0];
    assert!(f.rows[y].segs.iter().any(|s| s.bg == Some(Ink::Pal(BACK_HUE))), "{:?}", f.rows[y].segs);
    let y = rows_of(&f, "@37")[0];
    assert!(f.rows[y].segs.iter().any(|s| s.bg == Some(Ink::Pal(BACK_HUE))), "{:?}", f.rows[y].segs);
}

/// The % DONE cell ([`crate::progress`]) in COMPACT and the RAIL: the
/// number alone. COMPACT at the right end of a card's first row (`42`,
/// `~42`, `?`, `⋯`; an asking card's frozen number in NEEDS YOU; a done
/// card nothing: its green is its done mark); the RAIL on a row of its own
/// under the cap, only where the frame has a row to spare.
fn progress_rows() -> Vec<String> {
    let main = [("space_index", "1"), ("space_color", "#b4befe")];
    let agent = |i: u32, id: &str, st: &str, title: &str, more: &[(&str, &str)]| {
        let since = since(600, st);
        let mut set: Vec<(&str, &str)> = vec![("state", st), ("summary", title), ("since", &since), ("kind", "claude")];
        set.extend_from_slice(&main);
        set.extend_from_slice(more);
        row("main", i, id, &set)
    };
    let rep = |pct: u8, ago: i64| format!("{pct} {} 0 - running tests", NOW - ago);
    let (fresh, stale, old, frozen) = (rep(42, 10), rep(42, 400), rep(42, 1000), rep(70, 2000));
    let (young, silent) = ((NOW - 20).to_string(), (NOW - 400).to_string());
    vec![
        row("main", 0, "@1", &[("home", "1"), ("space_index", "1"), ("space_color", "#b4befe")]),
        agent(1, "@2", "running", "Sidebar", &[("progress", &fresh)]),
        agent(2, "@3", "running", "Parser", &[("progress", &stale)]),
        agent(3, "@4", "running", "Notch", &[("progress", &old)]),
        agent(4, "@5", "running", "Fresh", &[("turn_start", &young)]),
        agent(5, "@6", "running", "Silent", &[("turn_start", &silent)]),
        agent(6, "@7", "needs-input", "Asks", &[("progress", &frozen), ("detail_kind", "ask"), ("detail", "which?")]),
        agent(7, "@8", "done", "Finished", &[("progress", &fresh)]),
        agent(8, "@9", "idle", "Resting", &[]),
    ]
}

#[test]
fn compact_shows_the_number_alone() {
    let v = view_of_rows(progress_rows(), "@9");
    let f = layout(&v, 14, 40, &opts(Mode::Compact));
    let t = texts(&f);
    let first = |win: &str| t[rows_of(&f, win)[0]].clone();
    for (win, end) in [("@2", " 42"), ("@3", " 42"), ("@4", " ~42"), ("@5", " ⋯"), ("@6", " ?"), ("@7", " 70")] {
        assert!(first(win).ends_with(end), "{win}: {t:#?}");
        assert_eq!(dwidth(&first(win)), 14);
    }
    // Fresh bold text; stale and old dimmer; `?` peach.
    let last = |win: &str| f.rows[rows_of(&f, win)[0]].segs.iter().rev().find(|s| !s.text.trim().is_empty()).cloned().unwrap();
    assert_eq!(last("@2"), bold("42", "sky"));
    assert_eq!(last("@3"), seg("42", PCT_DIM));
    assert_eq!(last("@4"), seg("~42", super::super::PLACEHOLDER));
    assert_eq!(last("@6"), seg("?", "peach"));
    // Done and idle: no number, no ✓.
    for win in ["@8", "@9"] {
        assert!(rows_of(&f, win).iter().all(|&y| !t[y].contains(['✓', '?', '%']) && !t[y].trim_end().ends_with("42")), "{win}: {t:#?}");
    }
    // Every height: exact sizes, nothing past the width.
    for h in 1..=40u16 {
        check_shape(&layout(&v, 14, h, &opts(Mode::Compact)), 14, h, "progress compact");
        check_shape(&layout(&v, 4, h, &opts(Mode::Rail)), 4, h, "progress rail");
    }
}

#[test]
fn the_rail_gives_the_number_a_spare_row() {
    let v = view_of_rows(progress_rows(), "@9");
    let f = layout(&v, 4, 40, &opts(Mode::Rail));
    let t = texts(&f);
    for (win, num) in [("@2", "▎ 42"), ("@4", "▎~42"), ("@5", "▎  ⋯"), ("@6", "▎  ?"), ("@7", "▌ 70")] {
        let ys = rows_of(&f, win);
        assert_eq!(ys.len(), 2, "{win}: {t:#?}");
        assert_eq!(t[ys[1]], num, "{win}: {t:#?}");
    }
    // Done and idle: one row.
    assert_eq!((rows_of(&f, "@8").len(), rows_of(&f, "@9").len()), (1, 1), "{t:#?}");
    // Only spare rows: given back top first (NEEDS YOU's, then the cards);
    // with none, every card one row.
    let f = layout(&v, 4, 12, &opts(Mode::Rail));
    let n: Vec<usize> = ["@7", "@2", "@3"].iter().map(|w| rows_of(&f, w).len()).collect();
    assert_eq!(n, [2, 2, 1], "{:#?}", texts(&f));
    let f = layout(&v, 4, 10, &opts(Mode::Rail));
    for win in ["@2", "@3", "@4", "@5", "@6", "@7"] {
        assert!(rows_of(&f, win).len() <= 1, "{win}: {:#?}", texts(&f));
    }
}

/// COMPACT: a working card's ETR right before its number (`~12m 42`),
/// always shown: on the first row where that row still keeps the name
/// ETR_NAME_ROOM cells and the card keeps its height (20 columns), else on
/// a row of its own under the name (14 columns). Past its deadline, peach.
#[test]
fn compact_always_shows_the_etr() {
    let mut rows = progress_rows();
    let eta = |y: &mut String, at: i64| {
        let mut c: Vec<String> = y.split('\x1f').map(String::from).collect();
        let k = crate::tmux::FIELDS.iter().position(|f| *f == "progress_eta").unwrap();
        c[k] = at.to_string();
        *y = c.join("\x1f");
    };
    // @2 fresh 42% with 12 min left; @7 (asking, frozen) one too: never shown.
    eta(&mut rows[1], NOW + 720);
    eta(&mut rows[6], NOW + 720);
    let v = view_of_rows(rows.clone(), "@9");
    // (which of the card's rows, its text, its last inked segment, its segments)
    let row = |w: u16, win: &str, last: bool| {
        let f = layout(&v, w, 40, &opts(Mode::Compact));
        let ys = rows_of(&f, win);
        let y = if last { *ys.last().unwrap() } else { ys[0] };
        (ys.len(), texts(&f)[y].clone(), f.rows[y].segs.iter().rev().find(|s| !s.text.trim().is_empty()).cloned().unwrap(), f.rows[y].segs.clone())
    };
    // 14 columns: the name alone on the first row, the stat row under it.
    let (n, t, ..) = row(14, "@2", false);
    assert!(n >= 2 && !t.contains('~') && !t.contains("42"), "{n} {t:?}");
    let (_, t, s, segs) = row(14, "@2", true);
    println!("|{t}|");
    assert!(t.ends_with(" ~12m 42") && t.trim() == "~12m 42", "{t:?}");
    assert_eq!((dwidth(&t), s), (14, bold("42", "sky")));
    assert!(segs.contains(&seg(" ~12m", "sky")));
    // 20 columns: on the first row, the card no taller for it.
    let (_, t, s, segs) = row(20, "@2", false);
    assert!(t.ends_with(" ~12m 42"), "{t:?}");
    assert_eq!((dwidth(&t), s), (20, bold("42", "sky")));
    assert!(segs.contains(&seg(" ~12m", "sky")));
    for w in [14, 20] {
        let f = layout(&v, w, 40, &opts(Mode::Compact));
        assert!(rows_of(&f, "@7").iter().all(|y| !texts(&f)[*y].contains('~')), "{:#?}", texts(&f));
    }
    // Over its deadline: peach.
    eta(&mut rows[1], NOW - 5);
    let v = view_of_rows(rows, "@9");
    for w in [14u16, 20] {
        let f = layout(&v, w, 40, &opts(Mode::Compact));
        let y = *rows_of(&f, "@2").iter().find(|y| texts(&f)[**y].contains('+')).unwrap();
        assert!(f.rows[y].segs.contains(&seg(" +1m", "peach")), "{:?}", f.rows[y].segs);
        assert!(texts(&f)[y].ends_with(" +1m 42"), "{:?}", texts(&f)[y]);
    }
    for w in 10u16..=30 {
        for h in [10u16, 40] {
            check_shape(&layout(&v, w, h, &opts(Mode::Compact)), w, h, "etr compact");
        }
    }
}

/// COMPACT: at every width a working card with an ETR shows it exactly
/// once, right before its number, and the number is the one the card shows
/// without an ETR. On the first row the card is no taller for it; on the
/// stat row the name has the first row to itself. With no rows to spare the
/// card is its one row again, the number at its end.
#[test]
fn compact_etr_sits_before_the_number_at_every_width() {
    let base = progress_rows();
    let mut rows = base.clone();
    let k = crate::tmux::FIELDS.iter().position(|f| *f == "progress_eta").unwrap();
    for i in [1, 2, 3] {
        let mut c: Vec<String> = rows[i].split('\x1f').map(String::from).collect();
        c[k] = (NOW + 3900).to_string();
        rows[i] = c.join("\x1f");
    }
    let (plain, with) = (view_of_rows(base, "@9"), view_of_rows(rows, "@9"));
    let (mut inline, mut under) = (0, 0);
    for w in 10u16..=30 {
        let (fp, fw) = (layout(&plain, w, 60, &opts(Mode::Compact)), layout(&with, w, 60, &opts(Mode::Compact)));
        for win in ["@2", "@3", "@4"] {
            let (yp, yw) = (rows_of(&fp, win), rows_of(&fw, win));
            let tp = &texts(&fp)[yp[0]];
            let num = &tp[tp.rfind(' ').unwrap()..];
            let hits: Vec<usize> = yw.iter().copied().filter(|y| texts(&fw)[*y].contains("~1h05")).collect();
            assert_eq!(hits.len(), 1, "{w} {win}: {:#?}", texts(&fw));
            let t = &texts(&fw)[hits[0]];
            assert!(t.ends_with(&format!(" ~1h05{num}")) && dwidth(t) == usize::from(w), "{w} {win}: {tp:?} / {t:?}");
            if hits[0] == yw[0] {
                assert_eq!(yp.len(), yw.len(), "{w} {win}: {:#?} / {:#?}", texts(&fp), texts(&fw));
                inline += 1;
            } else {
                assert_eq!(hits[0], *yw.last().unwrap());
                assert_eq!(t.trim(), format!("~1h05{num}"));
                assert!(!texts(&fw)[yw[0]].ends_with(num), "{w} {win}: {:#?}", texts(&fw));
                under += 1;
            }
        }
    }
    assert!(inline > 0 && under > 0, "{inline} {under}");
    // No rows to spare: one row each, the number still at its end, no ETR:
    // the very row the card shows without an ETR.
    let (fp, fw) = (layout(&plain, 14, TIGHT, &opts(Mode::Compact)), layout(&with, 14, TIGHT, &opts(Mode::Compact)));
    for win in ["@2", "@3", "@4"] {
        let (yp, yw) = (rows_of(&fp, win), rows_of(&fw, win));
        assert_eq!((yp.len(), yw.len()), (1, 1), "{win}: {:#?}", texts(&fw));
        let t = &texts(&fw)[yw[0]];
        assert!(!t.contains("~1h05") && t.ends_with(if win == "@4" { " ~42" } else { " 42" }), "{win}: {t:?}");
        assert_eq!(t, &texts(&fp)[yp[0]], "{win}");
    }
}

/// [`compact_etr_sits_before_the_number_at_every_width`]'s height with no
/// rows to spare: every card of [`progress_rows`] on its one row.
const TIGHT: u16 = 9;

/// `field` of a snapshot row set to `val`.
fn set_field(r: &mut String, field: &str, val: &str) {
    let mut c: Vec<String> = r.split('\x1f').map(String::from).collect();
    let k = crate::tmux::FIELDS.iter().position(|f| *f == field).unwrap();
    c[k] = val.to_string();
    *r = c.join("\x1f");
}

/// COMPACT: a working card's height does not follow the clock. Its ETR's
/// text grows and shrinks as the minutes pass (`~10m` → `~9m`, `~1h05` →
/// `~1h` → `~59m`, `+9m` → `+10m`), and whether it sits on the first row or
/// on a stat row of its own is decided at its widest, so the same card one
/// minute later is exactly as tall, at every width.
#[test]
fn compact_card_height_holds_as_the_etr_ticks() {
    // (Seconds left at one tick; the next tick is a minute later. Over its
    // deadline, a report older than the deadline: a stale number.)
    let runs: [(i64, &[i64]); 2] = [(10, &[600, 540, 3900, 3600, 3540]), (700, &[-540, -600])];
    for name in ["abcdefghij", "Sidebar", "refactor sidebar", "abcdefghijklmnopq"] {
        for w in 10u16..=30 {
            for (age, ticks) in runs {
                let mut seen: Option<(usize, usize)> = None;
                for &left in ticks {
                    let mut rows = progress_rows();
                    set_field(&mut rows[1], "summary", name);
                    set_field(&mut rows[1], "progress", &format!("42 {} 0 - running tests", NOW - age));
                    set_field(&mut rows[1], "progress_eta", &(NOW + left).to_string());
                    let f = layout(&view_of_rows(rows, "@9"), w, 60, &opts(Mode::Compact));
                    let ys = rows_of(&f, "@2");
                    // (The ETR is on the card: the run is what it claims.)
                    assert!(ys.iter().any(|y| texts(&f)[*y].contains(['~', '+'])), "{name:?} w={w} {left}s: {:#?}", texts(&f));
                    let got = (ys.len(), rows_of(&f, "@3")[0]);
                    assert_eq!(*seen.get_or_insert(got), got, "{name:?} w={w} {left}s left: {:#?}", texts(&f));
                }
            }
        }
    }
}

/// COMPACT and the RAIL: a SEEDED working card (no report yet, agent-time's
/// ETR) shows its estimate `~33` in the stale number's ink, with its ETR
/// before it in COMPACT (`~8m ~33`, a stat row at 14, the first row at 20);
/// the RAIL the estimate alone on its spare row (`▎~33`). Its height holds
/// as the clock moves the estimate (`~1` → `~95`) and the ETR, and the
/// first report shows the agent's own number, bold.
#[test]
fn a_seed_shows_an_estimate_in_compact_and_the_rail() {
    let seed = |rows: &mut Vec<String>, age: i64, left: i64| {
        set_field(&mut rows[1], "progress", &format!("0 {} 0 -", NOW - age));
        set_field(&mut rows[1], "progress_eta", &(NOW + left).to_string());
        set_field(&mut rows[1], "progress_seed", "1");
    };
    let mut rows = progress_rows();
    seed(&mut rows, 240, 480);
    let v = view_of_rows(rows, "@9");
    let last = |f: &crate::sidebar::Frame, y: usize| f.rows[y].segs.iter().rev().find(|s| !s.text.trim().is_empty()).cloned().unwrap();
    // 14 columns: the stat row under the name.
    let f = layout(&v, 14, 40, &opts(Mode::Compact));
    let y = *rows_of(&f, "@2").last().unwrap();
    let t = &texts(&f)[y];
    assert!(t.ends_with(" ~8m ~33") && dwidth(t) == 14, "{t:?}");
    assert_eq!(last(&f, y), seg("~33", PCT_DIM));
    assert!(f.rows[y].segs.contains(&seg(" ~8m", PCT_DIM)), "{:?}", f.rows[y].segs);
    // 20 columns: on the first row.
    let f = layout(&v, 20, 40, &opts(Mode::Compact));
    let y = rows_of(&f, "@2")[0];
    assert!(texts(&f)[y].ends_with(" ~8m ~33"), "{:?}", texts(&f)[y]);
    // The rail: the estimate alone, on its spare row.
    let f = layout(&v, 4, 40, &opts(Mode::Rail));
    let ys = rows_of(&f, "@2");
    assert_eq!((ys.len(), texts(&f)[ys[1]].as_str()), (2, "▎~33"), "{:#?}", texts(&f));
    assert_eq!(last(&f, ys[1]), seg("~33", PCT_DIM));
    for h in 1..=40u16 {
        check_shape(&layout(&v, 14, h, &opts(Mode::Compact)), 14, h, "seed compact");
        check_shape(&layout(&v, 4, h, &opts(Mode::Rail)), 4, h, "seed rail");
    }
    // The card's height holds while the clock runs (a 12-minute seed from
    // just in to overdue), at every width.
    for w in 10u16..=30 {
        let mut seen: Option<(usize, usize)> = None;
        for (age, left) in [(5, 715), (240, 480), (660, 60), (719, 1), (900, -180)] {
            let mut rows = progress_rows();
            seed(&mut rows, age, left);
            let f = layout(&view_of_rows(rows, "@9"), w, 60, &opts(Mode::Compact));
            check_shape(&f, w, 60, "seed ticks");
            let ys = rows_of(&f, "@2");
            assert!(ys.iter().any(|y| texts(&f)[*y].contains(" ~") && texts(&f)[*y].contains(['m'])), "w={w} {age}: {:#?}", texts(&f));
            let got = (ys.len(), rows_of(&f, "@3")[0]);
            assert_eq!(*seen.get_or_insert(got), got, "w={w} {age}s in: {:#?}", texts(&f));
        }
    }
    // The first report replaces it: the agent's number, bold sky.
    let mut rows = progress_rows();
    seed(&mut rows, 240, 480);
    set_field(&mut rows[1], "progress", &format!("20 {} 0 - wiring", NOW - 5));
    set_field(&mut rows[1], "progress_seed", "");
    let f = layout(&view_of_rows(rows.clone(), "@9"), 20, 40, &opts(Mode::Compact));
    let y = rows_of(&f, "@2")[0];
    assert!(texts(&f)[y].ends_with(" ~8m 20"), "{:?}", texts(&f)[y]);
    assert_eq!(last(&f, y), bold("20", "sky"));
    let f = layout(&view_of_rows(rows, "@9"), 4, 40, &opts(Mode::Rail));
    assert_eq!(texts(&f)[rows_of(&f, "@2")[1]], "▎ 20");
}

/// The seed in COMPACT and the RAIL beside reported numbers, the frames the
/// report quotes (`cargo test print_seed -- --nocapture`).
#[test]
fn print_seed_compact() {
    let mut rows = progress_rows();
    set_field(&mut rows[1], "progress", &format!("0 {} 0 -", NOW - 240));
    set_field(&mut rows[1], "progress_eta", &(NOW + 480).to_string());
    set_field(&mut rows[1], "progress_seed", "1");
    set_field(&mut rows[1], "summary", "Seeded");
    set_field(&mut rows[2], "progress", &format!("33 {} 0 - x", NOW - 10));
    set_field(&mut rows[2], "progress_eta", &(NOW + 480).to_string());
    set_field(&mut rows[2], "summary", "Reported");
    let v = view_of_rows(rows, "@9");
    for (mode, w) in [(Mode::Compact, 20u16), (Mode::Compact, 14), (Mode::Rail, 4)] {
        let f = layout(&v, w, 40, &opts(mode));
        println!("--- {mode:?} {w}");
        for (y, l) in texts(&f).iter().enumerate() {
            if ["@2", "@3"].iter().any(|win| rows_of(&f, win).contains(&y)) {
                println!("|{l}|");
            }
        }
    }
}

/// COMPACT: with rows to spare after the cards' own, a working card whose
/// name its stat card cuts on one line gets its two-line name BEFORE an
/// idle card's name takes a second line ([`fill`]: live cut names first).
#[test]
fn a_working_cut_name_gets_rows_before_idle_cards() {
    let main = [("space_index", "1"), ("space_color", "#b4befe")];
    let agent = |i: u32, id: &str, st: &str, title: &str, more: &[(&str, &str)]| {
        let since = since(600, st);
        let mut set: Vec<(&str, &str)> = vec![("state", st), ("summary", title), ("since", &since), ("kind", "claude")];
        set.extend_from_slice(&main);
        set.extend_from_slice(more);
        row("main", i, id, &set)
    };
    let rep = format!("42 {} 0 - running tests", NOW - 10);
    let eta = (NOW + 720).to_string();
    let rows = vec![
        row("main", 0, "@1", &[("home", "1"), ("space_index", "1"), ("space_color", "#b4befe")]),
        agent(1, "@2", "running", "refactor sidebar", &[("progress", &rep), ("progress_eta", &eta)]),
        agent(2, "@3", "idle", "waiting on review comments", &[]),
        agent(3, "@4", "idle", "another long idle name", &[]),
    ];
    let v = view_of_rows(rows, "@1");
    let mut grown = false;
    let mut last = 0;
    for h in 4u16..=16 {
        let f = layout(&v, 14, h, &opts(Mode::Compact));
        let t = texts(&f);
        let work = rows_of(&f, "@2");
        // The stat card with its name on one line, cut: 2 rows, the stat row last.
        let cut = work.len() == 2 && t[work[1]].contains("~12m");
        // No idle card on two lines while the working name is cut, whether
        // [`fill`] gave the row or the roomiest level did.
        let two = ["@3", "@4"].iter().filter(|w| rows_of(&f, w).len() == 2).count();
        assert!(!(cut && two > 0), "h={h}: {t:#?}");
        // The case itself: the spare row went to the working card's name.
        grown |= work.len() == 3 && two == 0;
        // More rows never make the working card shorter.
        if (6..=14).contains(&h) {
            assert!(work.len() >= last, "h={h}: {} < {last}: {t:#?}", work.len());
            last = work.len();
        }
    }
    assert!(grown);
}

/// The renders the report quotes (`cargo test print_progress_compact -- --nocapture`).
#[test]
fn print_progress_compact() {
    let v = view_of_rows(progress_rows(), "@9");
    for (mode, w) in [(Mode::Compact, 14u16), (Mode::Rail, 4)] {
        let f = layout(&v, w, 30, &opts(mode));
        println!("--- {mode:?} {w}");
        for l in texts(&f) {
            println!("|{l}|");
        }
    }
}

/// COMPACT and the RAIL flag a missing report (`?`) only on Claude Code:
/// a codex (or any other harness) working an hour with no report says `⋯`.
#[test]
fn compact_flags_only_claude_code() {
    let mut rows = progress_rows();
    let since = since(3600, "running");
    let set = [("state", "running"), ("summary", "Codex job"), ("since", since.as_str()), ("kind", "codex"), ("space_index", "1"), ("space_color", "#b4befe")];
    rows.push(row("main", 9, "@10", &set));
    let v = view_of_rows(rows, "@9");
    let f = layout(&v, 14, 40, &opts(Mode::Compact));
    let t = texts(&f);
    assert!(t[rows_of(&f, "@10")[0]].ends_with(" ⋯"), "{t:#?}");
    assert!(t[rows_of(&f, "@6")[0]].ends_with(" ?"), "claude still flagged: {t:#?}");
    let f = layout(&v, 4, 40, &opts(Mode::Rail));
    let ys = rows_of(&f, "@10");
    assert_eq!(texts(&f)[ys[1]], "▎  ⋯", "{:#?}", texts(&f));
}
