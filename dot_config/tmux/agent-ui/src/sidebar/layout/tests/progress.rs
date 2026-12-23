//! The % DONE cell ([`crate::progress`]) on today's full cards: the main
//! stat at the right end of a working card's first row (` 42%`), dim when
//! stale, `~42%` when old, `⋯` / `?%` before the first report, frozen on
//! an asking card, no second `✓` on a done one, a parent's span filled from
//! its children; and every width from 16 to 60 still fits.

use super::*;

/// A report `ago` seconds old, `pct` and `until`, of the turn stamped 0
/// (the fixture windows have no `@agent_turn_start`).
fn report(pct: u8, ago: i64, until: Option<u8>) -> String {
    format!("{pct} {} 0 {} running tests", NOW - ago, until.map_or("-".to_string(), |u| u.to_string()))
}

/// One working agent (@1, `main`), lettered, with options `set`.
fn working(set: &[(&str, &str)]) -> ViewModel {
    let mut x = a("main", 1, "running", "Tmux Agent Sidebar");
    for (k, v) in set {
        x = x.with(k, v);
    }
    lettered(view(vec![x], None))
}

/// The first row of @1's card and its segments.
fn card_row(f: &Frame) -> (String, Vec<Seg>) {
    let y = find(f, " Tm");
    (texts(f)[y].clone(), f.rows[y].segs.clone())
}

/// Every row exactly `w` cells.
fn fits(f: &Frame, w: u16) {
    for r in &f.rows {
        assert_eq!(dwidth(&r.text()), usize::from(w), "{w}: {:#?}", texts(f));
    }
}

/// A fresh report: ` 42%` bold sky at the first row's right end (one
/// pad cell from the tile's edge), the state word before it (at 40
/// columns its glyph: the title keeps its whole first).
#[test]
fn a_fresh_report_is_the_cards_main_stat() {
    let v = working(&[("progress", &report(42, 10, None))]);
    let f = layout(&v, 40, 30, &Opts::default());
    let (t, segs) = card_row(&f);
    assert!(t.contains("Tmux Agent Sidebar") && t.trim_end().ends_with("⠋  42%"), "{t:?}");
    let (t, _) = card_row(&layout(&v, 44, 30, &Opts::default()));
    assert!(t.contains("Tmux Agent Sidebar") && t.trim_end().ends_with("⠋ working  42%"), "{t:?}");
    assert!(segs.contains(&bold(" 42%", "sky")), "{segs:?}");
    // The age is on the second row's right edge, as before.
    let y = find(&f, "Tmux");
    assert!(texts(&f)[y + 1].trim_end().ends_with("1m"), "{:#?}", texts(&f));
}

/// Stale (over 5 min) dim, old (over 15) `~42%` faint; never reported, `⋯`
/// under a minute into the turn, else `?%` in peach; a value over 95 shows
/// 95.
#[test]
fn the_cell_by_age_and_first_report() {
    let cell = |set: &[(&str, &str)]| {
        let (t, segs) = card_row(&layout(&working(set), 40, 30, &Opts::default()));
        let s = segs.iter().rev().find(|s| !s.text.trim().is_empty()).cloned().unwrap();
        (t, s)
    };
    let (_, s) = cell(&[("progress", &report(42, 400, None))]);
    assert_eq!(s, seg(" 42%", dim(true)));
    let (_, s) = cell(&[("progress", &report(42, 1000, None))]);
    assert_eq!(s, seg("~42%", PLACEHOLDER));
    let (_, s) = cell(&[("progress", &report(99, 5, None))]);
    assert_eq!(s, bold(" 95%", "sky"));
    // No report: the turn began 30 s ago, then 5 min ago.
    let (_, s) = cell(&[("turn_start", &(NOW - 30).to_string())]);
    assert_eq!(s, seg("   ⋯", dim(true)));
    let (_, s) = cell(&[("turn_start", &(NOW - 300).to_string())]);
    assert_eq!(s, seg("  ?%", "peach"));
    // A report stamped in another turn still shows (a peer's message
    // restamped the window's turn; only the indicator's unset ends a
    // report), aged from its own epoch: reported 100 s ago, ` 60%` fresh.
    let (_, s) = cell(&[("turn_start", &(NOW - 50).to_string()), ("progress", &format!("60 {} {} - x", NOW - 100, NOW - 900))]);
    assert_eq!(s, bold(" 60%", "sky"));
    // Malformed: no report.
    let (_, s) = cell(&[("progress", "lots")]);
    assert_eq!(s, seg("  ?%", "peach"));
    // A harness reporting cannot be enforced on: `⋯`, dim, however old the
    // turn (codex, opencode, an unknown one); a report shows as anywhere.
    for (k, v) in [("kind", "codex"), ("kind", "opencode"), ("kind", ""), ("harness", "agy")] {
        let (_, s) = cell(&[(k, v), ("turn_start", &(NOW - 3000).to_string())]);
        assert_eq!(s, seg("   ⋯", dim(true)), "{k}={v}");
    }
    let (_, s) = cell(&[("kind", "codex"), ("progress", &report(42, 10, None))]);
    assert_eq!(s, bold(" 42%", "sky"));
    // abby runs Claude Code (its kind `claude`): flagged like claude.
    let (_, s) = cell(&[("harness", "abby"), ("turn_start", &(NOW - 300).to_string())]);
    assert_eq!(s, seg("  ?%", "peach"));
}

/// An asking agent's NEEDS YOU card keeps its last number, frozen (bold,
/// however old); with no report it shows none. A done card's `✓ done` is
/// its only done mark.
#[test]
fn asking_freezes_and_done_has_one_mark() {
    let ask = a("main", 1, "needs-input", "Tmux Agent Sidebar").with("detail_kind", "ask").with("detail", "Which deck?");
    let v = lettered(view(vec![ask.with("progress", &report(70, 5000, None))], None));
    let f = layout(&v, 40, 30, &Opts::default());
    let y = find(&f, "Tmux");
    assert!(texts(&f)[y].trim_end().ends_with("◉ asks  70%"), "{:#?}", texts(&f));
    assert!(f.rows[y].segs.contains(&bold(" 70%", "sky")));
    let ask = a("main", 1, "needs-input", "Tmux Agent Sidebar").with("detail_kind", "ask").with("detail", "Which deck?");
    let f = layout(&lettered(view(vec![ask], None)), 40, 30, &Opts::default());
    assert!(!texts(&f).iter().any(|l| l.contains('%')), "{:#?}", texts(&f));
    let done = a("main", 1, "done", "Tmux Agent Sidebar").with("progress", &report(80, 10, None));
    let f = layout(&lettered(view(vec![done], None)), 40, 30, &Opts::default());
    let t = texts(&f);
    assert!(t.iter().all(|l| l.matches('✓').count() <= 1) && !t.iter().any(|l| l.contains('%')), "{t:#?}");
    assert!(t.iter().any(|l| l.contains("✓ done")), "{t:#?}");
}

/// A parent waiting on its tab children (`until`): pct + (until − pct) ×
/// their mean progress (a done child 1, one with no report 0).
#[test]
fn a_parents_span_fills_from_its_children() {
    let parent = a("main", 1, "running", "Tmux Agent Sidebar").with("progress", &report(40, 10, Some(80)));
    let done = a("main", 2, "done", "Parser kid").with("child", "@1");
    let half = a("main", 3, "running", "Docs kid").with("child", "@1").with("progress", &report(50, 10, None));
    let none = a("main", 4, "running", "Tests kid").with("child", "@1");
    let v = lettered(view(vec![parent, done, half, none], None));
    // (1 + 0.5 + 0) / 3 = 0.5: 40 + 40 × 0.5.
    let p = v.agents().find(|a| a.window_id == "@1").unwrap();
    assert_eq!(p.progress_cell(NOW as f64), Some(Pct::Fresh(60)));
    let f = layout(&v, 40, 30, &Opts::default());
    assert!(card_row(&f).0.trim_end().ends_with(" 60%"), "{:#?}", texts(&f));
}

/// From 16 to 60 columns every row fits; the cell stays on the working
/// card's first row at every width (the state word gives way first: at 34
/// it is its glyph; at the narrowest, gone).
#[test]
fn the_cell_fits_every_width() {
    let v = working(&[("progress", &report(42, 10, None)), ("detail_kind", "run"), ("detail", "Bash cargo test")]);
    let mut busy = busy();
    for a in busy.spaces.iter_mut().flat_map(|s| s.agents.iter_mut()) {
        a.progress = crate::progress::Report::parse(&report(42, 10, None));
    }
    for w in 16u16..=60 {
        let f = layout(&v, w, 30, &Opts::default());
        fits(&f, w);
        let (t, _) = card_row(&f);
        assert!(t.trim_end().ends_with("42%") || t.trim_end().ends_with(" 42"), "{w}: {t:?}");
        fits(&layout(&busy, w, 58, &Opts::default()), w);
        fits(&layout(&lettered(busy.clone()), w, 58, &Opts::default()), w);
    }
    let at = |w: u16| card_row(&layout(&v, w, 30, &Opts::default())).0;
    assert!(at(44).contains("Tmux Agent Sidebar ") && at(44).ends_with("⠋ working  42%  "), "{:?}", at(44));
    assert!(at(34).contains("Tmux Agent Sidebar ") && at(34).ends_with("⠋  42%  "), "{:?}", at(34));
    // The narrowest: the number alone.
    assert!(!at(16).contains('⠋') && at(16).trim_end().ends_with(" 42"), "{:?}", at(16));
}

/// The renders the report quotes (`cargo test print_progress -- --nocapture`).
#[test]
fn print_progress_cards() {
    let rows = [
        a("main", 1, "running", "Tmux Agent Sidebar").with("progress", &report(42, 10, None))
            .with("detail_kind", "run").with("detail", "Bash cargo test"),
        a("main", 2, "running", "Parser rewrite").with("progress", &report(63, 420, None)),
        a("main", 3, "running", "Notch hover spring").with("progress", &report(30, 1200, None)),
        a("main", 4, "running", "Fresh turn").with("turn_start", &(NOW - 20).to_string()),
        a("main", 5, "running", "Silent agent").with("turn_start", &(NOW - 400).to_string()),
        a("main", 6, "needs-input", "Kua Yu focus timing").with("detail_kind", "ask").with("detail", "Which deck?")
            .with("progress", &report(70, 900, None)),
    ];
    let v = lettered(view(rows.into_iter().collect(), Some("@9")));
    for w in [40u16, 34, 16] {
        let f = layout(&v, w, 30, &Opts::default());
        println!("--- full {w}");
        for l in texts(&f).iter().filter(|l| !l.trim().is_empty()) {
            println!("|{l}|");
        }
    }
}

/// A narrow one-line card in its short form (the number alone: no extras)
/// has no diff click: a click on the number goes to the agent, never into
/// a diff it does not draw. Wherever a diff click remains, it is over the
/// drawn badge (`+48`). Every title length, letters or not, working or
/// asking, 16 to 60 columns.
#[test]
fn the_short_form_has_no_diff_click() {
    use crate::insight::{DiffStat, Insight, Kind};
    let ins = Insight {
        kind: Kind::Claude,
        transcript: "/nonexistent/t.jsonl".into(),
        doing: None,
        todo: None,
        prompt: None,
        ctx_used: None,
        ctx_window: crate::insight::WINDOW_1M,
        diff: Some(DiffStat { added: 48, removed: 12, files: 3 }),
        diff_known: true,
        dirty_files: Vec::new(),
        touched: 3,
        ..Default::default()
    };
    let map: std::collections::BTreeMap<String, Insight> = [("@1".to_string(), ins)].into_iter().collect();
    let (mut shorts, mut badges) = (0, 0);
    for title in ["A", "Ab", "Abc", "Abcd", "Abcdef", "Abcdefghij", "Abcdefghijklmnop"] {
        for st in ["running", "needs-input"] {
            for flag in [false, true] {
                let x = || {
                    let x = a("main", 1, st, title).with("progress", &report(42, 10, None));
                    if flag { x.with("workflow", "1") } else { x }
                };
                for lettered_view in [false, true] {
                    let mut v = view(vec![x()], None);
                    if lettered_view {
                        v = lettered(v);
                    }
                    crate::insight::fill(&mut v, &map);
                    for w in 16u16..=60 {
                        let f = layout(&v, w, 30, &Opts::default());
                        let y = f.agents.clone().find(|&y| f.rows[y].covers.iter().any(|c| c.1 == "@1")).unwrap();
                        let l = texts(&f)[y].clone();
                        let short = !l.contains('%') && l.trim_end().ends_with("42");
                        shorts += usize::from(short);
                        // (Its first row, and a second one under it.)
                        let card = [y, y + 1].into_iter().filter(|&r| r == y || f.rows.get(r).is_some_and(|n| n.covers.is_empty()));
                        for r in card {
                            let l = texts(&f)[r].clone();
                            let t: Vec<char> = l.chars().collect();
                            for (x0, x1, tg) in &f.rows[r].targets {
                                if matches!(tg, Target::Diff(_)) {
                                    badges += 1;
                                    let under: String = t[usize::from(*x0)..usize::from(*x1)].iter().collect();
                                    assert!(!(short && r == y) && under.starts_with('+'), "{title} {st} {w}: a diff click over {under:?} in {l:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(shorts > 0 && badges > 0, "{shorts} {badges}");
}

/// A report `ago` seconds old with an ETR whose deadline is `left` seconds
/// from NOW (negative: over): `@agent_progress` and `@agent_progress_eta`.
fn with_etr(pct: u8, ago: i64, left: i64) -> [(&'static str, String); 2] {
    [("progress", report(pct, ago, None)), ("progress_eta", (NOW + left).to_string())]
}

fn working_etr(pct: u8, ago: i64, left: i64, more: &[(&str, &str)]) -> ViewModel {
    let e = with_etr(pct, ago, left);
    let mut set: Vec<(&str, &str)> = e.iter().map(|(k, v)| (*k, v.as_str())).collect();
    set.extend_from_slice(more);
    working(&set)
}
/// The last non-blank segment of @1's first row (its % cell).
fn last_seg(f: &Frame) -> Seg {
    card_row(f).1.iter().rev().find(|s| !s.text.trim().is_empty()).cloned().unwrap()
}

/// The ETR segment of @1's first row (` ~12m`, ` +3m`), if drawn.
fn etr_of(f: &Frame) -> Option<Seg> {
    card_row(f).1.iter().find(|s| s.text.starts_with(" ~") || s.text.starts_with(" +")).cloned()
}

/// The column of the `%` on @1's first row (None: no `%`).
fn pct_col(f: &Frame) -> Option<usize> {
    let t = card_row(f).0;
    t.find('%').map(|i| dwidth(&t[..i]))
}

/// A working card's ETR sits right BEFORE its number, one token in the
/// number's ink, never bold (`⠋  ~12m  80%`): the % stays the row's last
/// cell. At 44 columns the state word gives way to it (the spinner stays).
/// From an hour, 5-minute steps.
#[test]
fn the_etr_sits_before_a_working_number() {
    let v = working_etr(80, 10, 720, &[]);
    let f = layout(&v, 44, 30, &Opts::default());
    let (t, segs) = card_row(&f);
    assert!(t.contains("Tmux Agent Sidebar") && t.trim_end().ends_with("⠋  ~12m  80%"), "{t:?}");
    assert_eq!(last_seg(&f), bold(" 80%", "sky"));
    assert!(segs.contains(&seg(" ~12m", "sky")), "{segs:?}");
    let t = card_row(&layout(&working_etr(40, 10, 95 * 60, &[]), 44, 30, &Opts::default())).0;
    assert!(t.trim_end().ends_with(" ~1h35  40%"), "{t:?}");
    // A stale number's ETR is dim like it; an old one's faint.
    assert_eq!(etr_of(&layout(&working_etr(42, 400, 600, &[]), 44, 30, &Opts::default())), Some(seg(" ~10m", dim(true))));
    assert_eq!(etr_of(&layout(&working_etr(42, 1000, 600, &[]), 44, 30, &Opts::default())), Some(seg(" ~10m", PLACEHOLDER)));
}

/// The % keeps its column whatever the ETR says or whether there is one:
/// rows with and without an ETR line their % up at every width, and the
/// ETR's own width changing (`~10m` → `~9m`, `~1h` → `~1h05`, `+9m` →
/// `+10m`) never moves it.
#[test]
fn the_pct_keeps_its_column() {
    let more = [("detail_kind", "run"), ("detail", "Bash cargo test")];
    let none = working(&[("progress", &report(80, 10, None)), more[0], more[1]]);
    for w in 16u16..=60 {
        let base = pct_col(&layout(&none, w, 30, &Opts::default()));
        for (ago, left) in [(10, 600), (10, 540), (10, 3600), (10, 3900), (290, -9 * 60), (290, -10 * 60 + 20), (10, 95 * 60)] {
            let f = layout(&working_etr(80, ago, left, &more), w, 30, &Opts::default());
            fits(&f, w);
            assert_eq!(pct_col(&f), base, "{w} {left}: {:?}", card_row(&f).0);
        }
    }
}

/// Past its deadline: `+3m`, time over, in peach (the `?%` cell's warning
/// colour, not NEEDS YOU's red), still counting.
#[test]
fn an_overdue_etr_counts_up_in_peach() {
    let v = working_etr(63, 290, -180, &[]);
    let f = layout(&v, 44, 30, &Opts::default());
    assert!(card_row(&f).0.trim_end().ends_with(" +3m  63%"), "{:?}", card_row(&f).0);
    assert_eq!(etr_of(&f), Some(seg(" +3m", "peach")));
    let later = layout(&v, 44, 30, &Opts { now: Some((NOW + 120) as f64), ..Opts::default() });
    assert_eq!(etr_of(&later).map(|s| s.text), Some(" +5m".into()));
}

/// No new report: the ETR counts down from its deadline at each redraw
/// (a fixed clock moved by hand), to `~1m` at it, then over.
#[test]
fn the_etr_counts_down_live() {
    let v = working_etr(80, 10, 720, &[]);
    let at = |dt: i64| etr_of(&layout(&v, 44, 30, &Opts { now: Some((NOW + dt) as f64), ..Opts::default() })).unwrap().text;
    assert_eq!((at(0), at(240), at(690), at(720), at(781)), (" ~12m".into(), " ~8m".into(), " ~1m".into(), " ~1m".into(), " +1m".into()));
}

/// Nothing before an asking card's frozen number, a done card, `?%`, `⋯`,
/// or a report without an ETR.
#[test]
fn no_etr_but_beside_a_working_number() {
    let e = with_etr(70, 10, 600);
    let ask = a("main", 1, "needs-input", "Tmux Agent Sidebar").with("detail_kind", "ask").with("detail", "Which deck?")
        .with(e[0].0, &e[0].1).with(e[1].0, &e[1].1);
    let done = a("main", 1, "done", "Tmux Agent Sidebar").with(e[0].0, &e[0].1).with(e[1].0, &e[1].1);
    for v in [lettered(view(vec![ask], None)), lettered(view(vec![done], None))] {
        let t = texts(&layout(&v, 44, 30, &Opts::default()));
        assert!(!t.iter().any(|l| l.contains("~10m")), "{t:#?}");
    }
    // An ETR with no report (the indicator unset it): `?%`, no ETR.
    let t = card_row(&layout(&working(&[("turn_start", &(NOW - 300).to_string()), ("progress_eta", &(NOW + 600).to_string())]), 44, 30, &Opts::default())).0;
    assert!(t.trim_end().ends_with("?%") && !t.contains('~'), "{t:?}");
    let t = card_row(&layout(&working(&[("progress", &report(42, 10, None))]), 44, 30, &Opts::default())).0;
    assert!(t.trim_end().ends_with(" 42%"), "{t:?}");
}

/// Short of room the ETR is the FIRST thing to go, whole (never cut): the
/// title keeps DOING_MIN with it (34), past that it goes while the glyph
/// and the number stay (26), and the narrowest is the number alone (16).
/// Every width from 16 to 60 still fits, with the ETR or without it.
#[test]
fn the_etr_goes_first_and_whole() {
    let v = working_etr(80, 10, 720, &[("detail_kind", "run"), ("detail", "Bash cargo test")]);
    let at = |w: u16| card_row(&layout(&v, w, 30, &Opts::default())).0;
    assert!(at(40).contains("Tmux Agent Sidebar ") && at(40).ends_with("⠋  ~12m  80%  "), "{:?}", at(40));
    assert!(at(34).ends_with("⠋  ~12m  80%  "), "{:?}", at(34));
    assert!(at(26).ends_with("⠋  80%  ") && !at(26).contains('~'), "{:?}", at(26));
    assert!(at(16).trim_end().ends_with(" 80") && !at(16).contains('~'), "{:?}", at(16));
    for w in 16u16..=60 {
        let f = layout(&v, w, 30, &Opts::default());
        fits(&f, w);
        let t = card_row(&f).0;
        // Whole or not at all, and only ever right before the number.
        assert!(t.trim_end().ends_with("~12m  80%") || !t.contains('~'), "{w}: {t:?}");
        assert!(t.contains("80%") || t.trim_end().ends_with(" 80"), "{w}: {t:?}");
    }
}

/// The ETR goes BEFORE the state glyph: wherever the card without an ETR
/// keeps its spinner, the card with one keeps it too (a short title, 4
/// cells, is where an ETR could otherwise win by dropping the glyph).
#[test]
fn the_etr_goes_before_the_glyph() {
    for title in ["tmux", "ab", "Tmux Agent Sidebar"] {
        let x = |etr: bool| {
            let mut x = a("main", 1, "running", title).with("progress", &report(80, 10, None));
            if etr {
                x = x.with("progress_eta", &(NOW + 720).to_string());
            }
            lettered(view(vec![x], None))
        };
        let (plain, with) = (x(false), x(true));
        let mut shown = 0;
        for w in 16u16..=60 {
            let row = |v: &ViewModel| {
                let f = layout(v, w, 30, &Opts::default());
                let y = f.agents.clone().find(|&y| f.rows[y].covers.iter().any(|c| c.1 == "@1")).unwrap();
                texts(&f)[y].clone()
            };
            let (p, e) = (row(&plain), row(&with));
            if p.contains('⠋') {
                assert!(e.contains('⠋'), "{title} {w}: {p:?} / {e:?}");
            }
            shown += usize::from(e.contains("~12m"));
        }
        assert!(shown > 0, "{title}: never shown");
    }
}

/// A SEED `ago` seconds old (tmux-mcp's, a job's opening: 0%, no label)
/// whose ETR's deadline is `left` seconds from NOW, marked
/// `@agent_progress_seed`.
fn seeded(ago: i64, left: i64) -> [(&'static str, String); 3] {
    [("progress", format!("0 {} 0 -", NOW - ago)), ("progress_eta", (NOW + left).to_string()), ("progress_seed", "1".into())]
}

fn working_seeded(ago: i64, left: i64, more: &[(&str, &str)]) -> ViewModel {
    let s = seeded(ago, left);
    let mut set: Vec<(&str, &str)> = s.iter().map(|(k, v)| (*k, v.as_str())).collect();
    set.extend_from_slice(more);
    working(&set)
}

/// A SEEDED working card (no report of its own yet, agent-time's ETR): the
/// ETR as any working card's, then `~33%` in the card's dim (an estimate,
/// never the bold sky of a reported number), its `%` in a reported card's
/// column at every width; counting with the clock; overdue `+3m ~95%`. An
/// asking card with only a seed shows neither. The first report: the
/// agent's own number, bold.
#[test]
fn a_seed_shows_an_estimate_beside_its_etr() {
    let v = working_seeded(240, 480, &[]);
    let f = layout(&v, 44, 30, &Opts::default());
    let (t, segs) = card_row(&f);
    assert!(t.contains("Tmux Agent Sidebar") && t.trim_end().ends_with("⠋  ~8m ~33%"), "{t:?}");
    assert_eq!(last_seg(&f), seg("~33%", dim(true)));
    assert!(segs.contains(&seg(" ~8m", dim(true))), "{segs:?}");
    // The clock runs, nothing is written: halfway `~6m ~50%`; at the deadline
    // `~1m ~95%`; past it `+3m ~95%`, the ETR in peach.
    let at = |dt: i64| card_row(&layout(&v, 44, 30, &Opts { now: Some((NOW + dt) as f64), ..Opts::default() })).0;
    assert!(at(120).trim_end().ends_with("⠋  ~6m ~50%"), "{:?}", at(120));
    assert!(at(480).trim_end().ends_with("⠋  ~1m ~95%"), "{:?}", at(480));
    let f = layout(&working_seeded(900, -180, &[]), 44, 30, &Opts::default());
    assert!(card_row(&f).0.trim_end().ends_with("⠋  +3m ~95%"), "{:?}", card_row(&f).0);
    assert_eq!((etr_of(&f), last_seg(&f)), (Some(seg(" +3m", "peach")), seg("~95%", dim(true))));
    // Beside a reported card with the same ETR: the `%` in its column, every
    // row exactly the width, the estimate (`~33%`, or `~33` alone) at its end.
    let more = [("detail_kind", "run"), ("detail", "Bash cargo test")];
    let (seed, rep) = (working_seeded(240, 480, &more), working_etr(33, 10, 480, &more));
    for w in 16u16..=60 {
        let (fs, fr) = (layout(&seed, w, 30, &Opts::default()), layout(&rep, w, 30, &Opts::default()));
        fits(&fs, w);
        assert_eq!(pct_col(&fs), pct_col(&fr), "{w}: {:?} / {:?}", card_row(&fs).0, card_row(&fr).0);
        let t = card_row(&fs).0;
        assert!(t.trim_end().ends_with("~33%") || t.trim_end().ends_with(" ~33"), "{w}: {t:?}");
        assert!(t.contains("~8m ~33%") || !t.contains("~8m"), "{w}: {t:?}");
    }
    // Asking with only a seed: no number to freeze, no ETR.
    let s = seeded(240, 480);
    let ask = a("main", 1, "needs-input", "Tmux Agent Sidebar").with("detail_kind", "ask").with("detail", "Which deck?")
        .with(s[0].0, &s[0].1).with(s[1].0, &s[1].1).with(s[2].0, &s[2].1);
    let t = texts(&layout(&lettered(view(vec![ask], None)), 44, 30, &Opts::default()));
    assert!(!t.iter().any(|l| l.contains('%') || l.contains("~8m")), "{t:#?}");
    // The first report (the mark gone with it): the agent's number, bold.
    let f = layout(&working_etr(20, 5, 360, &[]), 44, 30, &Opts::default());
    assert!(card_row(&f).0.trim_end().ends_with("⠋  ~6m  20%"), "{:?}", card_row(&f).0);
    assert_eq!(last_seg(&f), bold(" 20%", "sky"));
}

/// The seed renders the report quotes, beside reported ones
/// (`cargo test print_seed -- --nocapture`).
#[test]
fn print_seed_cards() {
    let x = |a: A<'static>, set: &[(&'static str, String)]| set.iter().fold(a, |a, (k, v)| a.with(k, v));
    let rows = [
        x(a("main", 1, "running", "Seeded sidebar"), &seeded(240, 480)),
        x(a("main", 2, "running", "Reported sidebar"), &with_etr(33, 10, 480)),
        x(a("main", 3, "running", "Seed overdue"), &seeded(900, -180)),
        x(a("main", 4, "running", "Seed just in"), &seeded(5, 720)),
    ];
    let v = lettered(view(rows.into_iter().collect(), Some("@9")));
    for w in [44u16, 40, 34, 26, 16] {
        let f = layout(&v, w, 30, &Opts::default());
        println!("--- full {w}");
        for l in texts(&f).iter().filter(|l| !l.trim().is_empty()) {
            println!("|{l}|");
        }
    }
}

/// The renders the report quotes (`cargo test print_etr -- --nocapture`).
#[test]
fn print_etr_cards() {
    let e = |pct: u8, ago: i64, left: i64| with_etr(pct, ago, left);
    let (x, y, z) = (e(80, 10, 720), e(63, 290, -180), e(40, 10, 95 * 60));
    let rows = [
        a("main", 1, "running", "Tmux Agent Sidebar").with(x[0].0, &x[0].1).with(x[1].0, &x[1].1)
            .with("detail_kind", "run").with("detail", "Bash cargo test"),
        a("main", 2, "running", "Parser rewrite").with(y[0].0, &y[0].1).with(y[1].0, &y[1].1),
        a("main", 3, "running", "Notch hover spring").with(z[0].0, &z[0].1).with(z[1].0, &z[1].1),
        a("main", 4, "running", "No estimate").with("progress", &report(30, 10, None)),
        a("main", 5, "needs-input", "Kua Yu focus timing").with("detail_kind", "ask").with("detail", "Which deck?")
            .with(x[0].0, &x[0].1).with(x[1].0, &x[1].1),
    ];
    let v = lettered(view(rows.into_iter().collect(), Some("@9")));
    for w in [44u16, 40, 34, 26, 16] {
        let f = layout(&v, w, 30, &Opts::default());
        println!("--- full {w}");
        for l in texts(&f).iter().filter(|l| !l.trim().is_empty()) {
            println!("|{l}|");
        }
    }
}

/// The second row of @1's card.
fn under(f: &Frame) -> String {
    texts(f)[find(f, " Tm") + 1].clone()
}

const RUN: [(&str, &str); 2] = [("detail_kind", "run"), ("detail", "Bash cargo test")];
const GOAL: (&str, &str) = ("goal", "build 26 on the phone");

/// A working card with a goal says it on its second row, after the blue
/// `›`, where its live detail is without one; ETR, % and age stay put. It
/// stands over the activity blurb too.
#[test]
fn a_goal_takes_the_live_details_place() {
    let (plain, mut v) = (working_etr(80, 10, 720, &RUN), working_etr(80, 10, 720, &[RUN[0], RUN[1], GOAL]));
    for blurb in [None, Some("Running cargo test".to_string())] {
        v.spaces.iter_mut().flat_map(|s| s.agents.iter_mut()).for_each(|a| a.blurb = blurb.clone());
        let (f, p) = (layout(&v, 44, 30, &Opts::default()), layout(&plain, 44, 30, &Opts::default()));
        let (t, was) = (under(&f), under(&p));
        assert!(t.contains("› build 26 on the phone ") && t.trim_end().ends_with(" 1m"), "{t:?}");
        assert!(!t.contains("cargo") && was.contains("Bash cargo test"), "{t:?} / {was:?}");
        assert_eq!(card_row(&f), card_row(&p));
        assert!(f.rows[find(&f, " Tm") + 1].segs.contains(&seg("› ", "blue")));
    }
}

/// Only a working card: asking, done, idle and failed ones, and one that
/// owes an answer he has seen, draw exactly what they do without a goal. So
/// does a working one whose goal is unset or blank.
#[test]
fn no_goal_but_on_a_working_card() {
    let same = |x: &dyn Fn() -> A<'static>, goal: &str, why: &str| {
        let (v, p) = (lettered(view(vec![x().with("goal", goal)], None)), lettered(view(vec![x()], None)));
        for w in [16u16, 24, 30, 34, 44, 60] {
            let (f, p) = (layout(&v, w, 30, &Opts::default()), layout(&p, w, 30, &Opts::default()));
            assert_eq!(texts(&f), texts(&p), "{why} {w}");
            assert!(f.rows.iter().zip(&p.rows).all(|(a, b)| a.segs == b.segs), "{why} {w}");
        }
    };
    for (st, kind) in [("needs-input", "ask"), ("done", "done"), ("idle", "done"), ("failed", "fail")] {
        same(&|| a("main", 1, st, "Tmux Agent Sidebar").with("detail_kind", kind).with("detail", "Which deck?")
            .with("progress", &report(42, 10, None)), GOAL.1, st);
    }
    for goal in ["", "  ", "\t \x1b"] {
        same(&|| a("main", 1, "running", "Tmux Agent Sidebar").with("detail_kind", "run").with("detail", "Bash cargo test")
            .with("progress", &report(42, 10, None)).with("progress_eta", &(NOW + 720).to_string()), goal, "blank");
    }
    // Left behind: the indicator wiped the report and its ETR for a new ask.
    assert!(under(&layout(&working(&[RUN[0], RUN[1], GOAL]), 44, 30, &Opts::default())).contains("Bash cargo test"));
    assert!(under(&layout(&working(&[("progress", &report(42, 10, None)), RUN[0], RUN[1], GOAL]), 44, 30, &Opts::default())).contains("Bash cargo test"));
    let mut v = working_etr(42, 10, 720, &[RUN[0], RUN[1], GOAL]);
    v.spaces[0].agents[0].owed = true;
    assert!(under(&layout(&v, 44, 30, &Opts::default())).contains("Bash cargo test"));
}

/// Whatever the goal holds (controls, wide characters, any length), every
/// row is exactly the width at 16 to 60 columns, with no control character.
#[test]
fn a_hostile_goal_is_safe_at_every_width() {
    let long = "very long goal ".repeat(400);
    let wide = "構築二十六を電話で確認する🫠👩‍👩‍👧".repeat(8);
    for goal in [GOAL.1, "a\x1b[31m\x07 b\tc\u{9b}2J\x7f #[fg=red]#{q}", long.as_str(), wide.as_str(), "e\u{301}\u{301}\u{200b}\u{200d}x"] {
        for title in ["Tmux Agent Sidebar", "agent-ui/Tmux Agent Sidebar"] {
            let set = with_etr(80, 10, -180);
            let x = a("main", 1, "running", title).with("goal", goal).with(set[0].0, &set[0].1).with(set[1].0, &set[1].1);
            let v = lettered(view(vec![x], None));
            for w in 16u16..=60 {
                let f = layout(&v, w, 30, &Opts::default());
                fits(&f, w);
                assert!(!texts(&f).iter().any(|l| l.chars().any(char::is_control)), "{w} {goal:?}");
            }
        }
    }
}

/// A goal overdue before the report was stamped: `+3m`, in peach; without a
/// goal such a deadline is still no ETR.
#[test]
fn an_overdue_goal_draws_whatever_the_reports_age() {
    let f = layout(&working_etr(63, 10, -180, &[GOAL]), 44, 30, &Opts::default());
    assert!(card_row(&f).0.trim_end().ends_with(" +3m  63%"), "{:?}", card_row(&f).0);
    assert_eq!(etr_of(&f), Some(seg(" +3m", "peach")));
    let f = layout(&working_etr(63, 10, -180, &[]), 44, 30, &Opts::default());
    assert_eq!(etr_of(&f), None);
    assert!(card_row(&f).0.trim_end().ends_with("working  63%"), "{:?}", card_row(&f).0);
}

/// The overview's working card says it too (its own report's label under it
/// with room), and an asking one never.
#[test]
fn the_overview_says_the_goal() {
    use crate::overview::card::{body, doing};
    let v = working_etr(42, 10, 720, &[RUN[0], RUN[1], GOAL]);
    let x = v.agents().next().unwrap();
    assert_eq!(doing(x, None), GOAL.1);
    let t = crate::overview::model::Tile { agent: x, need: None, mood: crate::overview::model::Mood::Working, space: None };
    let rows: Vec<String> = body(&t, None, 60, 8, 8, NOW as f64).top.iter().map(|p| p.segs.iter().map(|s| s.text.as_str()).collect()).collect();
    let at = |s: &str| rows.iter().position(|r| r.contains(s));
    assert!(at(GOAL.1).is_some() && at("› running tests") > at(GOAL.1), "{rows:#?}");
    let v = working(&[("progress", &report(42, 10, None)), RUN[0], RUN[1]]);
    assert_eq!(doing(v.agents().next().unwrap(), None), "running tests");
    let v = view(vec![a("main", 1, "needs-input", "Tmux").with(GOAL.0, GOAL.1)], None);
    assert_eq!(v.agents().next().unwrap().goal_now(), None);
}

/// The renders the report quotes (`cargo test print_goal -- --nocapture`).
#[test]
fn print_goal_cards() {
    for w in [44u16, 30] {
        for (name, more) in [("before", &RUN[..]), ("after", &[RUN[0], RUN[1], GOAL][..])] {
            let f = layout(&working_etr(80, 10, 720, more), w, 30, &Opts::default());
            let y = find(&f, " Tm");
            println!("--- {name} {w}");
            texts(&f)[y..y + 3].iter().filter(|l| l.contains('▎')).for_each(|l| println!("|{l}|"));
        }
    }
}
