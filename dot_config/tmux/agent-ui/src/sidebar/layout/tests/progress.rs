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
