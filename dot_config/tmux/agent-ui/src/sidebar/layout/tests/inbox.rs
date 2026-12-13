//! THE INBOX VIEW (`@sidebar_view` `inbox`, [`crate::bands::View::Inbox`]):
//! the body by state over every space, in Full, Compact and Rail. Every
//! agent and shell on screen exactly once at every size, every row exactly
//! its width, the bands in order (NEEDS YOU, PINNED, WORKING, OPEN, the
//! shells), the WORKING header's `next` / `?N`, OPEN folding before
//! WORKING loses a card, clicks on the same targets as the by-space view.

use super::*;
use crate::bands::{self, BandOpts, View};
use crate::sidebar::layout::Mode;
use std::collections::BTreeMap;

/// A report `ago` seconds old (progress.rs's).
pub(super) fn report(pct: u8, ago: i64) -> String {
    format!("{pct} {} 0 - running tests", NOW - ago)
}

/// The inbox fixture rows, the client on `here`:
///
/// - main (⌘1, lavender): home @1; @2 working, 80% fresh (the client's);
///   @3 asking; @4 idle 14h; @5 idle PINNED (⌥W 1); shell @6 in notes;
/// - tmux (⌘2, teal): home @10; @11 working for 8m with no report (`?%`);
///   @12 working, 35% fresh; @13 idle 15h; @14 idle 15m; shell @15 (nvim);
/// - school (⌘3, pink): home @20; @21 idle 26h; @22 idle 1h.
///
/// So: 3 working, 5 open across 3 spaces, 2 shells, 1 asking, 1 pinned.
pub(super) fn inbox_rows() -> Vec<String> {
    let main = [("space_index", "1"), ("space_color", "#b4befe")];
    let tmux = [("space_index", "2"), ("space_color", "#94e2d5")];
    let school = [("space_index", "3"), ("space_color", "#f5c2e7")];
    let agent = |sess: &str, i: u32, id: &str, sp: &[(&str, &str)], st: &str, title: &str, ago: i64, more: &[(&str, &str)]| {
        let since = format!("{} {st}", NOW - ago);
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
    let (r80, r35) = (report(80, 20), report(35, 40));
    vec![
        home("main", "@1", &main),
        agent("main", 1, "@2", &main, "running", "Agent collaboration", 300, &[("detail_kind", "run"), ("detail", "Edit layout.rs"), ("progress", &r80)]),
        agent("main", 2, "@3", &main, "needs-input", "Kua Yu focus timing", 120, &[("detail_kind", "ask"), ("detail", "Which deck?")]),
        agent("main", 3, "@4", &main, "idle", "BBG TV feature", 14 * 3600, &[]),
        agent("main", 4, "@5", &main, "idle", "Class planning", 7200, &[("pinned", "100")]),
        shell("main", 5, "@6", &main, "/x/notes"),
        home("tmux", "@10", &tmux),
        agent("tmux", 1, "@11", &tmux, "running", "Master dashboard", 480, &[("detail_kind", "run"), ("detail", "cargo test")]),
        agent("tmux", 2, "@12", &tmux, "running", "Sidebar inbox view", 200, &[("progress", &r35)]),
        agent("tmux", 3, "@13", &tmux, "idle", "Weekly Bus Factor", 15 * 3600, &[]),
        agent("tmux", 4, "@14", &tmux, "idle", "Pause glow dismiss", 900, &[]),
        shell("tmux", 5, "@15", &tmux, "/x/agent-ui").replacen("zsh", "nvim", 1),
        home("school", "@20", &school),
        agent("school", 1, "@21", &school, "idle", "Todoist CS35L", 26 * 3600, &[]),
        agent("school", 2, "@22", &school, "idle", "Lecture 12 notes", 3600, &[]),
        row("stash", 1, "@901", &[("summary", "x"), ("stash_label", "Parked one"), ("stash_ts", "5")]),
    ]
}

/// The fixture as the sidebar builds it (letters, pin keys), the client on
/// @2, `@strip_scope` `scope`, `@sidebar_view` `opt` (the client row's
/// status tail, field 40).
fn built(scope: &str, opt: &str) -> ViewModel {
    built_of(inbox_rows(), ("@2", "main"), scope, opt)
}

/// `rows` as the sidebar builds them (letters, pin keys), the client on
/// `here` (window id, session), `@strip_scope` `scope`, `@sidebar_view`
/// `opt`.
pub(super) fn built_of(mut rows: Vec<String>, here: (&str, &str), scope: &str, opt: &str) -> ViewModel {
    let mut client = vec![String::new(), "client".into(), CLIENT.into(), here.0.into(), here.1.into(), "on".into(), scope.into(), String::new(), String::new()];
    client.extend((0..crate::tmux::STATUS_FORMATS.len()).map(|i| if i == 40 { opt.to_string() } else { String::new() }));
    rows.push(client.join("\x1f"));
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
    let keys: HashMap<String, u8> = v.pinned_agents().iter().take(9).zip(1u8..).map(|(a, n)| (a.window_id.clone(), n)).collect();
    crate::view::Agent::set_pin_keys(&mut v, &keys);
    v
}

/// The inbox, every space shown.
fn inbox() -> ViewModel {
    built("all", "inbox")
}

pub(super) fn mode(m: Mode) -> Opts {
    Opts { mode: m, ..Opts::default() }
}

/// The window ids the inbox must show: every pin, every agent of every
/// space (an asking one through its NEEDS YOU card), every shell.
pub(super) fn want(v: &ViewModel) -> BTreeMap<String, usize> {
    let mut w: BTreeMap<String, usize> = v.pinned.iter().map(|a| (a.window_id.clone(), 1)).collect();
    for sp in bands::all_groups(v) {
        for a in sp.agents.iter().chain(bands::shells_of(sp, v.shells)) {
            w.insert(a.window_id.clone(), 1);
        }
    }
    w
}

/// How many rows stand for each window.
pub(super) fn got(f: &Frame) -> BTreeMap<String, usize> {
    let mut g: BTreeMap<String, usize> = BTreeMap::new();
    for c in f.rows.iter().flat_map(|r| r.covers.iter()) {
        *g.entry(c.1.clone()).or_default() += 1;
    }
    g
}

/// Exactly `h` rows of exactly `w` cells.
pub(super) fn fits(f: &Frame, w: u16, h: u16, ctx: &str) {
    assert_eq!(f.rows.len(), usize::from(h), "{ctx}: {:#?}", texts(f));
    for r in &f.rows {
        assert_eq!(dwidth(&r.text()), usize::from(w), "{ctx}: {:#?}", texts(f));
    }
}

/// The first row standing for `win`.
pub(super) fn row_of<'f>(f: &'f Frame, win: &str) -> (usize, &'f Row) {
    f.rows.iter().enumerate().find(|(_, r)| r.covers.iter().any(|c| c.1 == win)).unwrap_or_else(|| panic!("{win} not in {:#?}", texts(f)))
}

/// The seam itself: the bands account for every agent and shell once.
#[test]
fn the_bands_account_for_everyone() {
    // (As the layout sees it: the pins split off their spaces.)
    let v = inbox().pins_split();
    assert_eq!(v.view, View::Inbox);
    let bs = bands::bands(&v, View::Inbox, BandOpts::of(&v));
    bands::accounting(&v, View::Inbox, &bs).unwrap();
    let ids = |k| bands::cards_of(&bs, k).iter().map(|c| c.agent.window_id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(bands::Kind::Working).len(), 3);
    assert_eq!(ids(bands::Kind::Open), ["@14", "@22", "@4", "@13", "@21"], "newest return first");
    assert_eq!(ids(bands::Kind::Shells).len(), 2);
}

/// `@sidebar_view` read off the client row: `inbox` (any case, padded) is
/// the inbox; unset or anything else the by-space view; `dump --json`
/// says which.
#[test]
fn the_option_picks_the_view() {
    assert_eq!(built("all", "").view, View::Spaces);
    assert_eq!(built("all", "spaces").view, View::Spaces);
    assert_eq!(built("all", "junk").view, View::Spaces);
    assert_eq!(built("all", " Inbox ").view, View::Inbox);
    assert_eq!(inbox().to_json().get("view").and_then(|j| j.as_str()), Some("inbox"));
    assert_eq!(built("all", "").to_json().get("view").and_then(|j| j.as_str()), Some("spaces"));
}

/// Full at 44x60: NEEDS YOU, PINNED, WORKING, OPEN, the shells, top to
/// bottom; no space headers; WORKING oldest turn first, OPEN newest return
/// first, one row each with its space tag; each agent once.
#[test]
fn full_draws_the_bands_in_order() {
    let v = inbox();
    let f = layout(&v, 44, 60, &Opts::default());
    let t = texts(&f);
    let at = |s: &str| find(&f, s);
    assert!(at("NEEDS YOU") < at("PINNED") && at("PINNED") < at("WORKING") && at("WORKING") < at("OPEN"), "{t:#?}");
    // Working: the band's order.
    let split = v.pins_split();
    let bs = bands::bands(&split, View::Inbox, BandOpts::of(&split));
    let ys: Vec<usize> = bands::cards_of(&bs, bands::Kind::Working).iter().map(|c| row_of(&f, &c.agent.window_id).0).collect();
    assert!(ys.windows(2).all(|p| p[0] < p[1]) && ys[0] > at("WORKING") && ys[2] < at("OPEN"), "{ys:?} {t:#?}");
    // Open: one row each, newest first, tagged with its space's name.
    let open = ["@14", "@22", "@4", "@13", "@21"].map(|w| row_of(&f, w).0);
    assert!(open.windows(2).all(|p| p[1] == p[0] + 1), "{open:?} {t:#?}");
    for (w, tag) in [("@14", "tmux"), ("@22", "school"), ("@4", "main")] {
        assert!(t[row_of(&f, w).0].contains(&format!("{tag} ")), "{w}: {t:#?}");
    }
    // The shells under OPEN, each with its space.
    let (s6, s15) = (row_of(&f, "@6").0, row_of(&f, "@15").0);
    assert!(s6 > open[4] && s15 > open[4] && t[s6].contains("main") && t[s15].contains("tmux"), "{t:#?}");
    // No space header in the body (the dock's spaces are below it).
    assert!(t[f.agents.clone()].iter().all(|l| !l.trim_start().starts_with("1 main")), "{t:#?}");
    assert_eq!(got(&f), want(&v), "{t:#?}");
}

/// The INBOX header heads the first band past PINNED (AGENTS' slot) with
/// the way back, `⌥V by space` (a click flips the view); narrow, the title
/// alone. In the inbox the classic title flips the view too, never the
/// (ignored) scope.
#[test]
fn the_inbox_header_offers_the_way_back() {
    let v = inbox();
    let f = layout(&v, 44, 60, &Opts::default());
    let t = texts(&f);
    let y = find(&f, " INBOX");
    assert!(t[y].trim_end().ends_with("⌥V by space"), "{t:#?}");
    assert!(f.rows[y].segs.contains(&bold("⌥V", "blue")), "{:?}", f.rows[y].segs);
    assert_eq!(f.rows[y].target_at(40), Some(&Target::View));
    assert_eq!(f.rows[y].target_at(3), None);
    assert!(find(&f, "PINNED") < y && t[y + 1].starts_with(" WORKING"), "{t:#?}");
    let n = layout(&v, 20, 60, &Opts::default());
    let l = &texts(&n)[find(&n, " INBOX")];
    assert!(!l.contains("⌥V") && dwidth(l) == 20, "{l:?}");
    // No AGENTS header, no scope hint anywhere in the inbox.
    assert!(!t.iter().any(|l| l.contains("AGENTS") || l.contains("⌥⇧V")), "{t:#?}");
    // The classic title (no usage card here): the view, not the scope.
    let title = f.rows[0].targets.iter().map(|x| &x.2).collect::<Vec<_>>();
    assert_eq!(title, [&Target::View], "{:?}", t[0]);
}

/// The WORKING header: `next <letter> 80%` (the highest fresh %) and `?1`
/// (one card silent past its first minute), narrower forms dropping parts.
#[test]
fn the_working_header_says_who_is_next() {
    let v = inbox();
    let l = |w: u16| texts(&layout(&v, w, 60, &Opts::default())).into_iter().find(|l| l.contains("WORKING")).unwrap();
    let next = v.spaces.iter().flat_map(|s| s.agents.iter()).find(|a| a.window_id == "@2").and_then(|a| a.letter).unwrap();
    let h = l(44);
    assert!(h.contains(&format!("next {next} 80% · ?1")), "{h:?}");
    // Narrow: whatever fits, never past the width.
    for w in [20u16, 24, 28, 32] {
        let h = l(w);
        assert_eq!(dwidth(&h), usize::from(w), "{h:?}");
    }
}

/// With an ETR, the header's NEXT carries it before the number (`next d
/// ~12m 80% · ?1`), and
/// it is the first part to go short of room, whole; the cards carry their
/// own beside their number.
#[test]
fn the_working_header_carries_the_etr() {
    let mut rows = inbox_rows();
    let eta = (NOW + 720).to_string();
    let i = rows.iter().position(|r| r.contains("Agent collaboration")).unwrap();
    let mut cells: Vec<String> = rows[i].split('\x1f').map(String::from).collect();
    let k = crate::tmux::FIELDS.iter().position(|f| *f == "progress_eta").unwrap();
    cells[k] = eta;
    rows[i] = cells.join("\x1f");
    let v = built_of(rows, ("@2", "main"), "all", "inbox");
    let l = |w: u16| texts(&layout(&v, w, 60, &Opts::default())).into_iter().find(|l| l.contains("WORKING")).unwrap();
    let next = v.spaces.iter().flat_map(|s| s.agents.iter()).find(|a| a.window_id == "@2").and_then(|a| a.letter).unwrap();
    assert!(l(44).contains(&format!("next {next} ~12m 80% · ?1")), "{:?}", l(44));
    for w in [20u16, 24, 28, 32, 36, 40] {
        let h = l(w);
        assert_eq!(dwidth(&h), usize::from(w), "{h:?}");
        assert!(h.contains("~12m 80%") || !h.contains('~'), "{w}: {h:?}");
    }
    assert!(!l(28).contains('~') && l(28).contains("80%"), "{:?}", l(28));
    let f = layout(&v, 44, 60, &Opts::default());
    let (_, r) = row_of(&f, "@2");
    assert!(r.text().contains("~12m  80%"), "{:?}", r.text());
}

/// Clicks: a WORKING card and an OPEN row go to their agent, a shell row
/// to its shell, as in the by-space view.
#[test]
fn clicks_hit_the_same_targets() {
    let v = inbox();
    let f = layout(&v, 44, 60, &Opts::default());
    let hit = |win: &str| {
        let (_, r) = row_of(&f, win);
        [2u16, 20, 40].map(|x| r.target_at(x).cloned())
    };
    for w in ["@11", "@4", "@21"] {
        for t in hit(w) {
            assert!(matches!(&t, Some(Target::Go { win, .. }) if win == w), "{w}: {t:?}");
        }
    }
    for t in hit("@15") {
        assert!(matches!(&t, Some(Target::Shell { win, .. }) if win == "@15"), "{t:?}");
    }
}

/// Every size, Full: exactly its size, everyone exactly once (shown,
/// folded or counted). Shorter: the steps only go up; OPEN folds whole
/// before WORKING loses a card; NEEDS YOU and PINNED keep theirs while
/// WORKING has any.
#[test]
fn full_every_size_fits_and_open_folds_first() {
    let v = inbox();
    let want = want(&v);
    for w in [26u16, 34, 44, 60] {
        let mut last = 0;
        for h in (3..=48u16).rev() {
            let f = layout(&v, w, h, &Opts::default());
            let ctx = format!("{w}x{h} step {}", f.agents_step);
            fits(&f, w, h, &ctx);
            assert_eq!(got(&f), want, "{ctx}: {:#?}", texts(&f));
            assert!(f.agents_step >= last, "{ctx}");
            last = f.agents_step;
            let shown = |win: &str| f.rows.iter().any(|r| r.covers.len() == 1 && r.covers[0].1 == win && !r.text().contains(" more"));
            let working = ["@2", "@11", "@12"].iter().filter(|x| shown(x)).count();
            let open = ["@4", "@13", "@14", "@21", "@22"].iter().filter(|x| shown(x)).count();
            if working < 3 {
                assert_eq!(open, 0, "{ctx}: {:#?}", texts(&f));
            }
            if working > 0 {
                assert!(shown("@5") && texts(&f).iter().any(|l| l.contains("Kua Yu")), "{ctx}: {:#?}", texts(&f));
            }
        }
    }
}

/// The fold itself (44 wide): first OPEN's oldest rows go into one
/// `+N more` line of letters, each a click to its agent.
#[test]
fn open_folds_from_its_oldest_row() {
    let v = inbox();
    let full = layout(&v, 44, 60, &Opts::default()).rows.len();
    assert_eq!(full, 60);
    let f = (8..40u16).rev().map(|h| layout(&v, 44, h, &Opts::default())).find(|f| texts(f).iter().any(|l| l.contains("+") && l.contains("more ·"))).unwrap();
    let t = texts(&f);
    let y = t.iter().position(|l| l.contains("more ·")).unwrap();
    let r = &f.rows[y];
    // The oldest is in the fold; the newest still a row of its own.
    assert!(r.covers.iter().any(|c| c.1 == "@21") && !r.covers.iter().any(|c| c.1 == "@14"), "{t:#?}");
    assert!(r.targets.iter().any(|(_, _, t)| matches!(t, Target::Go { win, .. } if win == "@21")), "{:?}", r.targets);
    // WORKING whole on two lines still.
    for w in ["@2", "@11", "@12"] {
        assert_eq!(f.rows.iter().filter(|r| r.covers.iter().any(|c| c.1 == w)).count(), 1, "{w}: {t:#?}");
    }
}

/// The fold spares what every other fold spares: the client's own idle
/// card (it keeps its lift) and one back from a snooze stay rows, even the
/// oldest; only the other idle cards fold, oldest first. Compact the same.
#[test]
fn open_fold_spares_the_own_and_the_back() {
    let rows: Vec<String> = inbox_rows()
        .into_iter()
        .map(|r| match r.split('\x1f').nth(2) {
            // @13 (idle 15h) back from a snooze half a minute ago.
            Some("@13") => ag("tmux", 3, "@13", "idle", "Weekly Bus Factor", 15 * 3600,
                &[("space_index", "2"), ("space_color", "#94e2d5"), ("snooze_back", &(NOW - 30).to_string())]),
            _ => r,
        })
        .collect();
    // The client on @21, the oldest idle card.
    let v = built_of(rows, ("@21", "school"), "all", "inbox");
    let me = v.spaces.iter().flat_map(|s| s.agents.iter()).find(|a| a.window_id == "@21").unwrap();
    assert!(me.is_current);
    let want = want(&v);
    let mut folded_any = false;
    for h in (8..40u16).rev() {
        let f = layout(&v, 44, h, &Opts::default());
        let ctx = format!("44x{h}");
        assert_eq!(got(&f), want, "{ctx}: {:#?}", texts(&f));
        for r in f.rows.iter().filter(|r| r.text().contains("more ·")) {
            folded_any = true;
            assert!(r.covers.iter().all(|c| c.1 != "@21" && c.1 != "@13"), "{ctx}: {:#?}", texts(&f));
            // Oldest first: @4 (14h) folds before @22 (1h), @14 (15m) last.
            let has = |w: &str| r.covers.iter().any(|c| c.1 == w);
            assert!(!has("@22") || has("@4"), "{ctx}: {:#?}", texts(&f));
            assert!(!has("@14") || has("@22"), "{ctx}: {:#?}", texts(&f));
        }
        let fc = layout(&v, 14, h, &mode(Mode::Compact));
        // (Its `○` fold row; a `+N` count line is the cut, not the fold.)
        for r in fc.rows.iter().filter(|r| r.covers.len() > 1 && r.text().trim_start().starts_with('○')) {
            assert!(r.covers.iter().all(|c| c.1 != "@21" && c.1 != "@13"), "compact {ctx}: {:#?}", texts(&fc));
        }
    }
    assert!(folded_any, "some height folds OPEN");
}

/// A space whose only agents ask: at every height and width the asking
/// agents are on screen (NEEDS YOU, else a ` … N more` line counting them),
/// never a blank row standing for nobody.
#[test]
fn asking_only_never_vanishes() {
    let rows = vec![
        row("main", 0, "@1", &[("home", "1"), ("space_index", "1")]),
        ag("main", 1, "@3", "needs-input", "Kua Yu focus timing", 120, &[("detail_kind", "ask"), ("detail", "Which deck?")]),
        ag("main", 2, "@4", "needs-input", "Second asker", 60, &[("detail_kind", "ask"), ("detail", "Q?")]),
    ];
    let v = built_of(rows, ("@1", "main"), "all", "inbox");
    assert_eq!(v.needs.len(), 2);
    let want = want(&v);
    for w in [20u16, 26, 34, 44] {
        for h in 2..=30u16 {
            let f = layout(&v, w, h, &Opts::default());
            let ctx = format!("{w}x{h}");
            fits(&f, w, h, &ctx);
            assert_eq!(got(&f), want, "{ctx}: {:#?}", texts(&f));
            for r in f.rows.iter().filter(|r| r.text().contains(" more")) {
                let n: usize = r.text().split("… ").nth(1).and_then(|t| t.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
                assert_eq!(n, r.covers.len(), "{ctx}: {:#?}", texts(&f));
            }
        }
    }
}

/// [`super::super::inbox::absorb`] counts agents, not the kids under them:
/// a parent with two kids and an asking agent read `… 2 more`.
#[test]
fn absorb_counts_agents_not_kids() {
    let rows = vec![
        row("main", 0, "@1", &[("home", "1"), ("space_index", "1")]),
        ag("main", 1, "@2", "running", "Parent", 300, &[]),
        ag("main", 2, "@3", "running", "Kid one", 200, &[("child", "@2")]),
        ag("main", 3, "@4", "running", "Kid two", 200, &[("child", "@2")]),
        ag("main", 4, "@5", "needs-input", "Asker", 60, &[("detail_kind", "ask"), ("detail", "Q?")]),
    ];
    let v = built_of(rows, ("@1", "main"), "all", "inbox");
    let mut seen = false;
    for h in 2..=12u16 {
        let f = layout(&v, 44, h, &Opts::default());
        for r in f.rows.iter().filter(|r| r.covers.iter().any(|c| c.1 == "@5") && r.covers.iter().any(|c| c.1 == "@2")) {
            assert!(r.text().contains("… 2 more") || r.text().contains("… 2 agents"), "44x{h}: {:#?}", texts(&f));
            seen |= r.text().contains("… 2 more");
        }
    }
    assert!(seen, "some height absorbs the asker into the parent's line");
}

/// OPEN's tag never passes for the title: a title equal to its space's
/// name, clipped, is not "whole" (the ⌘N form is tried instead).
#[test]
fn a_title_like_its_space_is_not_whole_when_clipped() {
    let rows = vec![
        row("main", 0, "@1", &[("home", "1"), ("space_index", "1")]),
        ag("main", 1, "@2", "idle", "main main main main main", 3600, &[("space_index", "1")]),
        row("tmux", 0, "@10", &[("home", "1"), ("space_index", "2")]),
    ];
    let v = built_of(rows, ("@10", "tmux"), "all", "inbox");
    for w in [30u16, 34, 38] {
        let f = layout(&v, w, 30, &Opts::default());
        let (_, r) = row_of(&f, "@2");
        let t = r.text();
        // Either the full title with the name tag, or the ⌘1 tag.
        assert!(t.contains("main main main main main") || t.contains("⌘1"), "{w}: {t:?}");
    }
}

/// The ladder draws each card's forms once a frame, not once a rung: at
/// 60 agents a frame draws at most a few times as many cards as it has.
#[test]
fn the_ladder_draws_each_card_a_few_times() {
    let v = sixty();
    let n = v.spaces.iter().map(|s| s.agents.len() + s.plain.len()).sum::<usize>() + v.pinned.len();
    for h in [90u16, 60, 40, 25, 12] {
        super::super::inbox::DRAWS.with(|d| d.set(0));
        let _ = layout(&v, 44, h, &Opts::default());
        let draws = super::super::inbox::DRAWS.with(|d| d.get());
        assert!(draws > 0 && draws <= 6 * n, "44x{h}: {draws} draws for {n} cards");
    }
}

/// 60 agents: every size still fits and accounts (a cheap sample).
#[test]
fn sixty_agents_fit_and_account() {
    let v = sixty();
    let want = want(&v);
    for (m, w) in [(Mode::Full, 26u16), (Mode::Full, 44), (Mode::Compact, 14), (Mode::Rail, 4)] {
        for h in (3..=90u16).step_by(9) {
            let f = layout(&v, w, h, &mode(m));
            let ctx = format!("{m:?} {w}x{h}");
            fits(&f, w, h, &ctx);
            let g = got(&f);
            assert!(g.values().all(|&n| n == 1), "{ctx}: {:#?}", texts(&f));
            if m == Mode::Full {
                assert_eq!(g, want, "{ctx}: {:#?}", texts(&f));
            }
        }
    }
}

/// The scope plays no part: one space's scope draws every space.
#[test]
fn the_scope_is_ignored() {
    let one = built("space", "inbox");
    assert!(one.scope.session.is_some());
    let f = layout(&one, 44, 60, &Opts::default());
    assert_eq!(got(&f), want(&inbox()), "{:#?}", texts(&f));
    for m in [Mode::Compact, Mode::Rail] {
        let w = if m == Mode::Rail { 4 } else { 14 };
        let f = layout(&one, w, 60, &mode(m));
        assert_eq!(got(&f), want(&inbox()), "{m:?} {:#?}", texts(&f));
    }
}

/// Compact and Rail, every height: exactly their size, nobody twice;
/// tall, everyone once; NEEDS YOU first.
#[test]
fn compact_and_rail_fit_and_account() {
    let v = inbox();
    let want = want(&v);
    for (m, w) in [(Mode::Compact, 14u16), (Mode::Compact, 20), (Mode::Rail, 4)] {
        for h in (1..=44u16).rev() {
            let f = layout(&v, w, h, &mode(m));
            let ctx = format!("{m:?} {w}x{h}");
            fits(&f, w, h, &ctx);
            let g = got(&f);
            assert!(g.values().all(|&n| n == 1), "{ctx}: {g:?} {:#?}", texts(&f));
            if h >= 30 {
                assert_eq!(g, want, "{ctx}: {:#?}", texts(&f));
            }
        }
        let f = layout(&v, w, 44, &mode(m));
        assert!(f.needs.start < f.agents.start, "{m:?}");
        // The labels (compact) in order.
        if m == Mode::Compact {
            let t = texts(&f);
            let y = |s: &str| t.iter().position(|l| l.contains(s)).unwrap_or_else(|| panic!("{s:?} {t:#?}"));
            assert!(y("working") < y("open"), "{t:#?}");
        }
    }
}

/// The by-space view is untouched by the option being unset or `spaces`:
/// every mode draws exactly what an old client row (no status tail at all,
/// as before the field existed) draws, row for row and cell for cell, and
/// keeps its scope.
#[test]
fn the_spaces_view_is_the_default() {
    let old = |scope: &str| {
        let mut rows = inbox_rows();
        rows.push(format!("\x1fclient\x1f{CLIENT}\x1f@2\x1fmain\x1fon\x1f{scope}\x1f"));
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
        let keys: HashMap<String, u8> = v.pinned_agents().iter().take(9).zip(1u8..).map(|(a, n)| (a.window_id.clone(), n)).collect();
        crate::view::Agent::set_pin_keys(&mut v, &keys);
        v
    };
    let frame = |f: &Frame| f.rows.iter().map(|r| (r.segs.clone(), r.bg, r.targets.clone(), r.covers.clone())).collect::<Vec<_>>();
    for scope in ["all", "space"] {
        let base = old(scope);
        assert_eq!(base.view, View::Spaces);
        for opt in ["", "spaces", "junk"] {
            let v = built(scope, opt);
            for (m, w, h) in [(Mode::Full, 44u16, 60u16), (Mode::Full, 44, 16), (Mode::Full, 30, 24), (Mode::Compact, 14, 40), (Mode::Rail, 4, 40)] {
                assert_eq!(frame(&layout(&v, w, h, &mode(m))), frame(&layout(&base, w, h, &mode(m))), "{scope} {opt:?} {m:?} {w}x{h}");
            }
        }
    }
    // This space's scope still holds there (school's agents are not drawn).
    let one = texts(&layout(&built("space", ""), 44, 60, &Opts::default()));
    assert!(!one.iter().any(|l| l.contains("Todoist")), "{one:#?}");
    let (a, b) = (built("all", ""), built("all", "spaces"));
    for (w, h) in [(44u16, 60u16), (44, 16)] {
        assert_eq!(texts(&layout(&a, w, h, &Opts::default())), texts(&layout(&b, w, h, &Opts::default())));
    }
    // And differs from the inbox (space headers, no WORKING band).
    let s = texts(&layout(&a, 44, 60, &Opts::default()));
    assert!(!s.iter().any(|l| l.contains("WORKING")), "{s:#?}");
}

/// The frames for review (`cargo test frames_for_review -- --ignored`):
/// Full 44x60, a short Full where OPEN folds, Compact, Rail.
#[test]
#[ignore]
fn frames_for_review() {
    let v = inbox();
    let mut out = String::new();
    let fold_h = (8..40u16).rev().find(|&h| texts(&layout(&v, 44, h, &Opts::default())).iter().any(|l| l.contains("more ·"))).unwrap();
    let cut_h = (6..fold_h).rev().find(|&h| layout(&v, 44, h, &Opts::default()).agents_step >= 4).unwrap_or(10);
    for (name, w, h, o) in [
        ("Full 44x60", 44u16, 60u16, Opts::default()),
        ("Full 44 short (OPEN folds)", 44, fold_h, Opts::default()),
        ("Full 44 shorter (cut)", 44, cut_h, Opts::default()),
        ("Full 30x36 (narrow)", 30, 36, Opts::default()),
        ("Compact 14x44", 14, 44, mode(Mode::Compact)),
        ("Compact 14x16", 14, 16, mode(Mode::Compact)),
        ("Rail 4x44", 4, 44, mode(Mode::Rail)),
    ] {
        let f = layout(&v, w, h, &o);
        out.push_str(&format!("=== {name} ({w}x{h}, step {}) ===\n", f.agents_step));
        for r in &f.rows {
            out.push('|');
            out.push_str(&initials(&r.text()));
            out.push_str("|\n");
        }
        out.push('\n');
    }
    let path = std::env::var("UNIT_G_FRAMES").unwrap_or_else(|_| "/private/tmp/claude-501/s/412011989078/scratchpad/unit-g-frames.txt".into());
    std::fs::write(path, out).unwrap();
}

/// One agent row (claude) `ago` seconds into state `st`.
pub(super) fn ag(sess: &str, i: u32, id: &str, st: &str, title: &str, ago: i64, more: &[(&str, &str)]) -> String {
    let since = format!("{} {st}", NOW - ago);
    let mut set: Vec<(&str, &str)> = vec![("state", st), ("summary", title), ("since", &since), ("kind", "claude")];
    set.extend_from_slice(more);
    row(sess, i, id, &set)
}

/// A big day: 3 spaces of 20 agents (working, idle, asking, failed, done;
/// two pinned), long wide-glyph titles, a shell each; the client on @2.
fn sixty() -> ViewModel {
    let mut rows = Vec::new();
    let states = ["running", "idle", "idle", "running", "needs-input", "idle", "failed", "done", "idle", "running"];
    for (s, sess) in ["main", "tmux", "school"].iter().enumerate() {
        rows.push(row(sess, 0, &format!("@{}", s * 100 + 1), &[("home", "1"), ("space_index", &(s + 1).to_string())]));
        for i in 1..=20u32 {
            let id = format!("@{}", s as u32 * 100 + 1 + i);
            let st = states[(i as usize + s) % states.len()];
            let title = format!("Agent 日本語タイトル number {i} in {sess} with a long title");
            let mut more: Vec<(&str, &str)> = if (i, s) == (3, 0) || (i, s) == (5, 1) { vec![("pinned", "100")] } else { vec![] };
            if st == "needs-input" {
                more.extend([("detail_kind", "ask"), ("detail", "What now?")]);
            }
            rows.push(ag(sess, i, &id, st, &title, 60 * i64::from(i) + s as i64 * 7, &more));
        }
        rows.push(row(sess, 30, &format!("@{}", s * 100 + 50), &[("path", "/x/日本語/very/long/folder/name/here")]));
    }
    built_of(rows, ("@2", "main"), "all", "inbox")
}

/// Frame times at 60 agents, inbox vs by-space (release:
/// `cargo test --release --lib sixty_agents_timing -- --ignored --nocapture`).
#[test]
#[ignore]
fn sixty_agents_timing() {
    let v = sixty();
    let mut sp = v.clone();
    sp.view = View::Spaces;
    for (name, vv) in [("inbox", &v), ("spaces", &sp)] {
        for h in [90u16, 60, 40, 25, 12] {
            let t = std::time::Instant::now();
            for _ in 0..5 {
                let _ = layout(vv, 44, h, &Opts::default());
            }
            let f = layout(vv, 44, h, &Opts::default());
            eprintln!("TIME {name} 44x{h} step {} astep {}: {:?}/frame", f.step, f.agents_step, t.elapsed() / 5);
        }
    }
}

/// An OPEN (idle) agent's family opens under its one row: a click on its
/// chip ([`Opts::kids_open`]) draws a row a child, each going to its child;
/// folded (the default), none. (Mack, 2026-12-13: "can't expand the
/// subagents in the sidebar for open, not running agents".)
#[test]
fn an_open_agents_family_opens_under_its_row() {
    let rows = vec![
        ag("main", 2, "@2", "idle", "Here", 60, &[]),
        ag("main", 3, "@3", "idle", "Idle parent", 600, &[]),
        ag("main", 4, "@4", "idle", "Kid one", 500, &[("child", "@3"), ("spawn_id", "s-a"), ("spawn_task", "First task")]),
        ag("main", 5, "@5", "idle", "Kid two", 400, &[("child", "@3"), ("spawn_id", "s-b"), ("spawn_task", "Second task")]),
    ];
    let v = built_of(rows, ("@2", "main"), "all", "inbox");
    let go = |w: &str| Target::Go { win: w.into(), session: "main".into() };
    let kid_rows = |f: &Frame| -> Vec<String> {
        texts(f).into_iter().filter(|t| t.contains("First task") || t.contains("Second task")).collect()
    };
    let folded = layout(&v, 44, 40, &Opts::default());
    let (y, parent) = row_of(&folded, "@3");
    assert!(parent.targets.iter().any(|(_, _, t)| *t == Target::Kids("@3".into())), "its chip: {:#?}", texts(&folded));
    assert_eq!(kid_rows(&folded), Vec::<String>::new());
    let open = layout(&v, 44, 40, &Opts { kids_open: vec!["@3".into()], ..Opts::default() });
    assert_eq!(kid_rows(&open).len(), 2, "{:#?}", texts(&open));
    assert_eq!(open.rows.len(), folded.rows.len(), "the frame keeps its height");
    let (y2, _) = row_of(&open, "@3");
    assert_eq!(y2, y);
    for (k, w) in ["@4", "@5"].iter().enumerate() {
        let r = &open.rows[y + 1 + k];
        assert!(r.targets.iter().any(|(_, _, t)| *t == go(w)), "row {k} goes to {w}: {:#?}", texts(&open));
    }
}
