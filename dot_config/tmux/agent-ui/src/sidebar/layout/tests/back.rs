//! BACK FROM A SNOOZE (`@snooze_back`, the module doc's "Back from a
//! snooze"): a snoozed tab that woke by itself wears a peach mark until Mack
//! lands on it. An otherwise idle card says `󰀠 back` with its age since it
//! woke, a shell wears the alarm for its prompt, the space's header and dock
//! row count them; nothing marked folds (aged, the idle tile, dormant), and
//! NEEDS YOU never lists it.

use super::*;

const H: i64 = 3600;

/// When the marked windows woke: 4 minutes before NOW.
const WOKE: i64 = NOW - 4 * 60;

fn home(s: &'static str, n: &str) -> A<'static> {
    a(s, 0, "", "zsh").with("home", "1").with("space_index", n)
}

/// Idle and unprompted for `ago` (its state stamp and `@thread_at`): out
/// of mind ([`aged`]) past the default fold, 4h.
fn out_of_mind(x: A<'static>, ago: i64) -> A<'static> {
    let mut x = x;
    x.set.retain(|(k, _)| *k != "since");
    let at = (NOW - ago).to_string();
    x.with("since", &format!("{at} idle")).with("thread_at", &at)
}

fn back(x: A<'static>) -> A<'static> {
    x.with("snooze_back", &WOKE.to_string())
}

/// `@spaces` on, every space shown, the client on main's working agent @2:
///
/// - main ⌘1: home @1; @2 working (the client's); @3 idle out of mind 5h,
///   BACK (`Weekly review`); @4 working, BACK (`Woke while working`); @5 idle
///   (`Plain idle`); shells @6 at a prompt in agent-ui, BACK, and @7 plain;
/// - work ⌘2: home @8; two idle out of mind 6h, 7h; a shell @11, BACK: not
///   dormant;
/// - calm ⌘3: home @12; two idle out of mind 6h, 7h: dormant (the control).
///
/// `marked`: with the marks (else the same view without one).
fn snoozy(marked: bool) -> ViewModel {
    scoped(snoozy_agents(marked), "@2", "main", "on", "all", "")
}

/// [`snoozy`]'s windows.
fn snoozy_agents(marked: bool) -> Vec<A<'static>> {
    let m = |x: A<'static>| if marked { back(x) } else { x };
    let ix = |x: A<'static>, n: &str| x.with("space_index", n);
    vec![
        home("main", "1"),
        ix(a("main", 1, "running", "Tmux Agent Sidebar").with("thread_at", &(NOW - 60).to_string()), "1"),
        ix(m(out_of_mind(a("main", 2, "idle", "Weekly review").with("detail_kind", "done").with("detail", "Drafted the summary"), 5 * H)), "1"),
        ix(m(a("main", 3, "running", "Woke while working")), "1"),
        ix(a("main", 4, "idle", "Plain idle"), "1"),
        ix(m(a("main", 5, "", "zsh").with("path", "/x/agent-ui")), "1"),
        ix(a("main", 6, "", "zsh").with("path", "/x/notes"), "1"),
        home("work", "2"),
        ix(out_of_mind(a("work", 1, "idle", "Syllabus sync"), 6 * H), "2"),
        ix(out_of_mind(a("work", 2, "idle", "Grade export"), 7 * H), "2"),
        ix(m(a("work", 3, "", "zsh").with("path", "/x/work")), "2"),
        home("calm", "3"),
        ix(out_of_mind(a("calm", 1, "idle", "Old thread"), 6 * H), "3"),
        ix(out_of_mind(a("calm", 2, "idle", "Older thread"), 7 * H), "3"),
    ]
}

/// The row of the agent card titled `title` (its first row: it covers it
/// alone).
fn card_of(v: &ViewModel, f: &Frame, title: &str) -> usize {
    let a = v.agents().chain(&v.pinned).find(|a| a.title == title).unwrap_or_else(|| panic!("no agent {title:?}"));
    let me = vec![(a.session.clone(), a.window_id.clone())];
    f.agents.clone().find(|&y| f.rows[y].covers == me).unwrap_or_else(|| panic!("no card for {title:?}: {:#?}", texts(f)))
}

/// The row of `name`'s space header in the agents section (a fold chip or
/// not).
fn head_of(f: &Frame, name: &str) -> usize {
    f.agents
        .clone()
        .find(|&y| is_group_header(&f.rows[y], usize::from(f.width)) && f.rows[y].targets.iter().any(|t| t.2 == Target::Session(name.into())))
        .unwrap_or_else(|| panic!("no {name:?} header in {:#?}", texts(f)))
}

/// The shell row of window `win`.
fn shell_of(f: &Frame, win: &str) -> usize {
    f.agents
        .clone()
        .find(|&y| f.rows[y].targets.iter().any(|t| matches!(&t.2, Target::Shell { win: w, .. } if w == win)))
        .unwrap_or_else(|| panic!("no shell {win}: {:#?}", texts(f)))
}

/// The view parses the mark onto agents and shells alike, and counts each
/// space's marked windows (agents and shells, never the home); nothing
/// marked is an attention agent or in NEEDS YOU.
#[test]
fn the_view_carries_the_mark() {
    let v = snoozy(true);
    let sp = |n: &str| v.spaces.iter().find(|s| s.name == n).unwrap();
    assert_eq!((sp("main").back, sp("work").back, sp("calm").back), (3, 1, 0));
    let a = v.agents().find(|a| a.title == "Weekly review").unwrap();
    assert_eq!((a.back, a.attention), (Some(WOKE), false));
    assert!(sp("main").shells().iter().any(|s| s.back == Some(WOKE) && s.path == "/x/agent-ui"));
    assert!(v.needs.iter().all(|n| n.agent.back.is_none()), "never NEEDS YOU");
    assert!(snoozy(false).spaces.iter().all(|s| s.back == 0));
}

/// An otherwise idle card: a peach rail down both rows, `󰀠 back` bold
/// peach on the right, the title bold, its age since it WOKE (4m, not its
/// idle 5h) on the second line. A louder state keeps its own look; an
/// unmarked idle card says nothing.
#[test]
fn an_idle_card_says_back() {
    let v = lettered(snoozy(true));
    let f = layout(&v, 34, 70, &Opts::default());
    let t = texts(&f);
    let y = card_of(&v, &f, "Weekly review");
    let r = &f.rows[y];
    assert_eq!(rows_of_card(&f, y), 2, "never an aged one-liner: {t:#?}");
    assert_eq!(r.segs[1], seg("▎", BACK_HUE), "{:?}", r.segs);
    assert_eq!(f.rows[y + 1].segs[1], seg("▎", BACK_HUE));
    assert!(r.segs.contains(&bold(format!("{BACK_GLYPH} {BACK_WORD}"), BACK_HUE)), "{:?}", r.segs);
    assert!(r.segs.iter().any(|s| s.bold && s.fg == Ink::Pal("text") && s.text.contains("Weekly")), "{:?}", r.segs);
    assert!(t[y + 1].trim_end().ends_with("4m"), "{t:#?}");
    assert!(!t[y].contains("5h") && !t[y + 1].contains("5h"), "{t:#?}");
    // Working and marked: working.
    let y = card_of(&v, &f, "Woke while working");
    assert!(t[y].contains("working") && !t[y].contains(BACK_GLYPH), "{:?}", t[y]);
    assert_eq!(f.rows[y].segs[1], seg("▎", "blue"));
    // Unmarked idle: no rail, no word.
    let y = card_of(&v, &f, "Plain idle");
    assert_eq!(f.rows[y].segs[1], seg(" ", "text"));
    assert!(!t[y].contains(BACK_GLYPH));
    // Narrow: the word goes to its glyph, still peach.
    let f = layout(&v, 20, 70, &Opts::default());
    let y = card_of(&v, &f, "Weekly review");
    assert!(f.rows[y].segs.contains(&bold(BACK_GLYPH, BACK_HUE)), "{:?}", f.rows[y].segs);
    // NEEDS YOU lists none of them.
    assert!(f.needs.clone().all(|y| !f.rows[y].text().contains("Weekly")), "{:#?}", texts(&f));
}

/// How many rows the card whose first row is `y` takes (2: a full card).
fn rows_of_card(f: &Frame, y: usize) -> usize {
    let go = f.rows[y].target_at(4).cloned();
    1 + usize::from(f.rows.get(y + 1).is_some_and(|r| r.covers.is_empty() && r.target_at(4).cloned() == go))
}

/// A marked shell: the peach alarm where the green `❯` goes, its label (the
/// cwd) peach; an unmarked one keeps its prompt. Folded into the shells'
/// line, its pill's label peach.
#[test]
fn a_shell_wears_the_alarm() {
    let v = lettered(snoozy(true));
    let f = layout(&v, 34, 70, &Opts::default());
    let r = &f.rows[shell_of(&f, "@6")];
    assert!(r.segs.contains(&bold(format!("{BACK_GLYPH} "), BACK_HUE)), "{:?}", r.segs);
    assert!(!r.text().contains('❯'), "{:?}", r.text());
    assert!(r.segs.iter().any(|s| s.text.contains("agent-ui") && s.fg == Ink::Pal(BACK_HUE)), "{:?}", r.segs);
    let r = &f.rows[shell_of(&f, "@7")];
    assert!(r.segs.contains(&bold(PROMPT, "green")) && !r.text().contains(BACK_GLYPH), "{:?}", r.segs);
    // The shells' line (the folding steps).
    let cx = Cx { w: 34, b: Badge::of(&v, &Bar::default()), now: v.now, spin: 0, home: None, cur: None, shells: true, resumes: false,
        stale_after: crate::view::STALE_AFTER_DEFAULT, fold_after: crate::view::FOLD_AFTER_DEFAULT, open: &[], kids: KidForm::Fold, kept: KeptForm::No, wrap: false, would_wrap: None };
    let main = v.spaces.iter().find(|s| s.name == "main").unwrap();
    let line = shells_line(&shells_of(main, true), cx, space_colour(main));
    assert!(line.segs.iter().any(|s| s.text.contains("agent-ui") && s.fg == Ink::Pal(BACK_HUE)), "{:?}", line.segs);
    assert!(line.segs.iter().any(|s| s.text.contains("notes") && s.fg == Ink::Pal("sub")), "{:?}", line.segs);
    // The client's own shell, marked: its own look wins (lavender rail,
    // the prompt, its path `text`), as compact's cap.
    let mut me = shells_of(main, true).into_iter().find(|s| s.window_id == "@6").unwrap().clone();
    me.is_current = true;
    let r = shell_row(&me, cx, space_colour(main));
    assert!(r.segs.contains(&seg(RAIL, "lavender")) && r.segs.contains(&bold(PROMPT, "green")), "{:?}", r.segs);
    assert!(!r.text().contains(BACK_GLYPH) && r.segs.iter().all(|s| s.fg != Ink::Pal(BACK_HUE)), "{:?}", r.segs);
}

/// The space's header and its dock row count the marked windows, agents and
/// shells: a peach `󰀠N` after the state counts; none without a mark.
#[test]
fn the_header_and_the_dock_count_them() {
    let v = snoozy(true);
    let f = layout(&v, 34, 70, &Opts::default());
    let t = texts(&f);
    let count = |n: usize| seg(format!("{BACK_GLYPH}{n}"), BACK_HUE);
    let main = &f.rows[head_of(&f, "main")];
    assert!(main.segs.contains(&count(3)), "{:?}", main.text());
    assert!(main.text().trim_end().ends_with(&format!("○2 {BACK_GLYPH}3")), "{:?}", main.text());
    let work = &f.rows[head_of(&f, "work")];
    assert!(work.segs.contains(&count(1)), "{:?}", work.text());
    assert!(!f.rows[head_of(&f, "calm")].text().contains(BACK_GLYPH), "{t:#?}");
    // The dock: every space a row here.
    let dock: Vec<&Row> = f.rows[f.spaces.clone()].iter().collect();
    let row = |n: &str| dock.iter().find(|r| r.text().contains(&format!(" {n} ")) || r.text().contains(&format!(" {n}"))).copied();
    assert!(row("main").is_some_and(|r| r.segs.contains(&count(3))), "{t:#?}");
    assert!(row("work").is_some_and(|r| r.segs.contains(&count(1))), "{t:#?}");
    assert!(row("calm").is_some_and(|r| !r.text().contains(BACK_GLYPH)), "{t:#?}");
    // No mark anywhere: no count anywhere.
    let f = layout(&snoozy(false), 34, 70, &Opts::default());
    assert!(!texts(&f).iter().any(|l| l.contains(BACK_GLYPH)), "{:#?}", texts(&f));
    // A dock chip: the alarm where no agent asks.
    let sp = v.spaces.iter().find(|s| s.name == "work").unwrap();
    assert!(space_pill(sp, false).segs.iter().any(|s| s.text.contains(BACK_GLYPH) && s.fg == Ink::Pal(BACK_HUE)));
}

/// Nothing marked folds: the out-of-mind agent keeps its card (unmarked it
/// is one line), a space holding a marked SHELL is not dormant (unmarked it
/// is), the control space folds either way; every agent accounted for.
#[test]
fn a_marked_window_never_folds() {
    for marked in [true, false] {
        let v = snoozy(marked);
        let f = layout(&v, 34, 70, &Opts::default());
        let t = texts(&f);
        assert_eq!(f.agents_step, 0, "{t:#?}");
        let y = card_of(&v, &f, "Weekly review");
        assert_eq!(rows_of_card(&f, y), if marked { 2 } else { 1 }, "marked {marked}: {t:#?}");
        let work = &f.rows[head_of(&f, "work")];
        let calm = &f.rows[head_of(&f, "calm")];
        assert_eq!(work.covers.is_empty(), marked, "work dormant only unmarked: {t:#?}");
        assert!(!calm.covers.is_empty() && calm.text().trim_end().ends_with(FOLD_SHUT), "{t:#?}");
        assert!(t.iter().any(|l| l.contains("Syllabus sync")) == marked, "{t:#?}");
        assert!(!work.text().contains(FOLD_SHUT) || !marked, "no fold chip while marked: {:?}", work.text());
        check_accounting(&format!("snoozy {marked}"), &v, &f);
    }
}

/// Under row pressure the marked idle agent never goes into the `○ K idle`
/// tile (its idle neighbours do); every agent is still accounted for at
/// every height.
#[test]
fn the_idle_tile_leaves_it_out() {
    let mut ag = vec![home("main", "1")];
    ag.push(a("main", 1, "running", "Tmux Agent Sidebar").with("space_index", "1"));
    ag.push(back(a("main", 2, "idle", "Weekly review")).with("space_index", "1"));
    for (i, t) in [(3, "Idle one"), (4, "Idle two"), (5, "Idle three")] {
        ag.push(a("main", i, "idle", t).with("space_index", "1"));
    }
    let v = scoped(ag, "@2", "main", "on", "all", "");
    let marked = v.agents().find(|a| a.title == "Weekly review").unwrap();
    let me = (marked.session.clone(), marked.window_id.clone());
    let mut folded = 0;
    for h in 8..40u16 {
        let f = layout(&v, 34, h, &Opts::default());
        check_accounting(&format!("tile 34x{h}"), &v, &f);
        for y in f.agents.clone().filter(|&y| f.rows[y].text().contains(" idle · ")) {
            folded += 1;
            assert!(!f.rows[y].covers.contains(&me), "34x{h}: {:#?}", texts(&f));
            assert!(!f.rows[y].text().contains("Weekly"), "34x{h}: {:#?}", texts(&f));
        }
    }
    assert!(folded > 0, "some height folds the idle agents");
}

/// Row pressure ranks a marked agent as WEAK attention, a tier under done:
/// after attention, in flight, the client's own and one with a message,
/// before a plain idle one (a seen finish among them).
#[test]
fn row_pressure_ranks_it_weak_attention() {
    let mut ag = snoozy_agents(true);
    ag.push(a("main", 7, "idle", "Just finished").with("detail_kind", "done").with("detail", "7 fixes applied")
        .with("since", &format!("{} idle", NOW - 120)).with("space_index", "1"));
    let v = scoped(ag, "@2", "main", "on", "all", "");
    let rank = |t: &str| promotion_rank(v.agents().find(|a| a.title == t).unwrap(), v.now);
    assert_eq!(rank("Weekly review"), 4);
    assert!(rank("Weekly review") < rank("Plain idle"));
    assert!(rank("Tmux Agent Sidebar") < rank("Weekly review"));
    assert!(rank("Woke while working") < rank("Weekly review"));
    // A finish Mack has seen (idle with its done message) is idle (the
    // library's show; no 10-minute "recently done"): under the mark.
    assert_eq!(rank("Just finished"), rank("Plain idle"));
    // A collapsed space keeps it first when it has one row to spare.
    let mut ag = vec![home("main", "1"), home("bulk", "2")];
    ag.push(a("main", 1, "running", "Tmux Agent Sidebar").with("space_index", "1"));
    for i in 1..=8 {
        ag.push(a("bulk", i, "idle", "Filler").with("space_index", "2"));
    }
    ag.push(back(a("bulk", 9, "idle", "Woken filler")).with("space_index", "2"));
    let v = scoped(ag, "@3", "main", "on", "all", "");
    let shows = (8..30u16).map(|h| layout(&v, 34, h, &Opts::default())).filter(|f| f.agents_step == 4).any(|f| {
        let t = texts(&f);
        t.iter().any(|l| l.contains("Woken filler")) && !t.iter().any(|l| l.contains("Filler") && !l.contains("Woken"))
    });
    assert!(shows, "some collapsed frame keeps the marked agent over its idle neighbours");
}

/// Collapsing whole spaces follows [`promotion_rank`]'s tiers: among spaces
/// with no attention agent, a space with only a MARKED agent collapses
/// before the client's own space and before one with work in flight.
#[test]
fn spaces_collapse_marked_before_current_and_busy() {
    let ix = |x: A<'static>, n: &str| x.with("space_index", n);
    let mut ag = vec![home("main", "1"), home("busy", "2"), home("woke", "3")];
    for i in 1..=4 {
        ag.push(ix(a("main", i, "idle", "Here idle"), "1"));
        ag.push(ix(a("busy", i, if i == 1 { "running" } else { "idle" }, "Busy one"), "2"));
        ag.push(ix(if i == 1 { back(a("woke", i, "idle", "Woke one")) } else { a("woke", i, "idle", "Woke one") }, "3"));
    }
    // (The client on main's first agent: @4.)
    let v = scoped(ag, "@4", "main", "on", "all", "");
    let collapsed = |f: &Frame, n: &str| !f.rows[head_of(f, n)].covers.is_empty();
    let mut seen = false;
    for h in 8..60u16 {
        let f = layout(&v, 34, h, &Opts::default());
        check_accounting(&format!("collapse 34x{h}"), &v, &f);
        if f.agents_step != 4 {
            continue;
        }
        let t = texts(&f);
        for other in ["main", "busy"] {
            assert!(!collapsed(&f, other) || collapsed(&f, "woke"), "34x{h}: {other} collapsed before woke: {t:#?}");
        }
        seen |= collapsed(&f, "woke") && !collapsed(&f, "busy") && !collapsed(&f, "main");
    }
    assert!(seen, "some frame collapses only the marked space");
}

/// A PINNED marked agent is drawn in PINNED, which folding never hides: it
/// does not keep its space from going dormant (the header's `󰀠1` still
/// counts it, as its state counts count the pins), and its pinned card says
/// `󰀠 back`.
#[test]
fn a_pinned_mark_does_not_hold_its_space_open() {
    let ix = |x: A<'static>| x.with("space_index", "2");
    let ag = vec![
        home("main", "1"),
        a("main", 1, "running", "Tmux Agent Sidebar").with("space_index", "1"),
        home("pins", "2"),
        ix(back(out_of_mind(a("pins", 1, "idle", "Pinned woke"), 6 * H)).with("pinned", "100")),
        ix(out_of_mind(a("pins", 2, "idle", "Idle two"), 6 * H)),
        ix(out_of_mind(a("pins", 3, "idle", "Idle three"), 7 * H)),
    ];
    let v = scoped(ag, "@2", "main", "on", "all", "").pins_split();
    assert_eq!(v.spaces.iter().find(|s| s.name == "pins").unwrap().back, 1);
    let f = layout(&v, 34, 70, &Opts::default());
    let t = texts(&f);
    let h = &f.rows[head_of(&f, "pins")];
    assert!(!h.covers.is_empty() && h.text().trim_end().ends_with(FOLD_SHUT), "dormant: {t:#?}");
    assert!(h.segs.contains(&seg(format!("{BACK_GLYPH}1"), BACK_HUE)), "{:?}", h.text());
    let y = card_of(&v, &f, "Pinned woke");
    assert!(f.pinned.contains(&y) && t[y].contains(BACK_WORD), "{t:#?}");
}

/// A CHILD is never marked: its own `@snooze_back` is ignored (its root's
/// card carries the mark), in the view, the counts and the folds; a space
/// whose only marked window is a child folds as dormant like any other.
#[test]
fn a_child_is_never_marked() {
    let ix = |x: A<'static>| x.with("space_index", "2");
    let ag = vec![
        home("main", "1"),
        a("main", 1, "running", "Tmux Agent Sidebar").with("space_index", "1"),
        home("nest", "2"),
        ix(out_of_mind(a("nest", 1, "idle", "Root"), 6 * H)),
        ix(back(out_of_mind(a("nest", 2, "idle", "Kid"), 6 * H)).with("child", "@4")),
        ix(out_of_mind(a("nest", 3, "idle", "Other"), 7 * H)),
    ];
    let v = scoped(ag, "@2", "main", "on", "all", "");
    let kid = v.agents().find(|a| a.title == "Kid").unwrap();
    assert!(kid.child_of.is_some() && kid.back.is_none(), "{:?} {:?}", kid.child_of, kid.back);
    assert_eq!(v.spaces.iter().find(|s| s.name == "nest").unwrap().back, 0);
    // (Even from the window alone: `@agent_child` set.)
    let w = crate::tmux::Window::parse(&row("nest", 2, "@5", &[("state", "idle"), ("child", "@4"), ("snooze_back", "5")])).unwrap();
    assert_eq!(crate::view::Agent::from_window(&w, false, None, NOW as f64).back, None);
    let v = v.kids_split();
    let f = layout(&v, 34, 70, &Opts::default());
    let t = texts(&f);
    let h = &f.rows[head_of(&f, "nest")];
    assert!(!h.covers.is_empty() && !h.text().contains(BACK_GLYPH), "dormant, no count: {t:#?}");
    assert!(!t.iter().any(|l| l.contains(BACK_GLYPH)), "{t:#?}");
}

/// The WHOLE row is the highlight (Mack, 2026-12-04): a marked idle card
/// sits on the peach tint ([`back_bg`]) on both its rows, as a done card on
/// its green; a marked shell's strip is peach instead of `term`, and its
/// pill in the shells' line too (its key-cap keeps its own ground). Louder
/// states, unmarked cards and the client's own keep their grounds.
#[test]
fn the_whole_row_is_peach() {
    let tinted = |r: &Row| r.bg == Some(back_bg()) || r.segs.iter().any(|s| s.bg == Some(back_bg()));
    let v = lettered(snoozy(true));
    let f = layout(&v, 34, 70, &Opts::default());
    let y = card_of(&v, &f, "Weekly review");
    assert!(tinted(&f.rows[y]) && tinted(&f.rows[y + 1]), "{:?}\n{:?}", f.rows[y], f.rows[y + 1]);
    for title in ["Woke while working", "Plain idle"] {
        let y = card_of(&v, &f, title);
        assert!(!tinted(&f.rows[y]) && !tinted(&f.rows[y + 1]), "{title}: {:?}", f.rows[y]);
    }
    assert!(tinted(&f.rows[shell_of(&f, "@6")]), "{:?}", f.rows[shell_of(&f, "@6")]);
    assert!(!tinted(&f.rows[shell_of(&f, "@7")]));
    // Unmarked, the same card is the zebra's.
    let u = lettered(snoozy(false));
    let g = layout(&u, 34, 70, &Opts::default());
    let y = card_of(&u, &g, "Weekly review");
    assert!(!tinted(&g.rows[y]), "{:?}", g.rows[y]);
    // The shells' line: the marked pill's bare cells peach, never its cap.
    let cx = Cx { w: 34, b: Badge::of(&v, &Bar::default()), now: v.now, spin: 0, home: None, cur: None, shells: true, resumes: false,
        stale_after: crate::view::STALE_AFTER_DEFAULT, fold_after: crate::view::FOLD_AFTER_DEFAULT, open: &[], kids: KidForm::Fold, kept: KeptForm::No, wrap: false, would_wrap: None };
    let main = v.spaces.iter().find(|s| s.name == "main").unwrap();
    let line = shells_line(&shells_of(main, true), cx, space_colour(main));
    assert!(line.segs.iter().any(|s| s.text.contains("agent-ui") && s.bg == Some(back_bg())), "{:?}", line.segs);
    assert!(line.segs.iter().all(|s| !(s.text.contains("notes") && s.bg == Some(back_bg()))), "{:?}", line.segs);
}
