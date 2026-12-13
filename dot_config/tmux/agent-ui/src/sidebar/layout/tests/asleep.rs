//! ASLEEP (agent sleep, `@agent_asleep`): a sleeping idle agent's row is an
//! idle row with ONE change, the sleep icon ([`ASLEEP_ICON`]) in its empty
//! word slot. Mack: "a little icon ... I don't want the whole tab to change
//! color or have anything super noticeable". Same rows, same backgrounds,
//! same title, cap, rail and age, in both views, Full and Compact, at every
//! width; the rail shows nothing (no room beside the letter cap).

use super::inbox::{built_of, inbox_rows, mode};
use super::kept::with;
use super::*;
use crate::sidebar::layout::Mode;
use std::collections::HashMap;

/// The idle agents of the inbox fixture (@5 pinned among them).
const IDLE: [&str; 6] = ["@4", "@5", "@13", "@14", "@21", "@22"];

/// The fixture, its idle agents asleep or not.
fn rows(asleep: bool) -> Vec<String> {
    let set: Vec<(&str, &str, &str)> = IDLE.iter().map(|w| (*w, "asleep", "999000 claude sid-z")).collect();
    if asleep {
        with(&inbox_rows(), &set)
    } else {
        inbox_rows()
    }
}

/// Every cell of a row: (its text, fg, bg, bold).
fn cells(r: &Row) -> Vec<(String, Ink, Option<Ink>, bool)> {
    r.segs.iter().flat_map(|s| s.text.chars().map(move |c| (c.to_string(), s.fg, s.bg, s.bold))).collect()
}

#[test]
fn an_asleep_row_differs_only_by_its_icon() {
    let icon = ASLEEP_ICON.to_string();
    // (Every mismatch, reported together.)
    let mut bad: Vec<String> = Vec::new();
    for (view, scope) in [("inbox", "all"), ("", "all"), ("", "")] {
        let (awake, asleep) = (built_of(rows(false), ("@2", "main"), scope, view), built_of(rows(true), ("@2", "main"), scope, view));
        assert!(asleep.agents().chain(&asleep.pinned).filter(|a| a.asleep).count() >= 5, "{view}: asleep agents");
        assert!(!awake.agents().chain(&awake.pinned).any(|a| a.asleep));
        for m in [Mode::Full, Mode::Compact, Mode::Rail] {
            let widths: &[u16] = match m {
                Mode::Full => &[34, 42, 60],
                Mode::Compact => &[14, 20],
                _ => &[6],
            };
            for &w in widths {
                let ctx = format!("{view:?}/{scope:?} {m:?} {w}");
                let (a, b) = (layout(&awake, w, 60, &mode(m)), layout(&asleep, w, 60, &mode(m)));
                if a.rows.len() != b.rows.len() {
                    bad.push(format!("{ctx}: {} rows / {}", a.rows.len(), b.rows.len()));
                    continue;
                }
                // Icons drawn per asleep agent, on the rows that stand for it
                // alone (its card's rows).
                let mut per: HashMap<String, usize> = HashMap::new();
                for (y, (ra, rb)) in a.rows.iter().zip(&b.rows).enumerate() {
                    let row = format!("{ctx} row {y}: {:?} / {:?}", ra.text(), rb.text());
                    if (ra.bg, &ra.covers, &ra.targets) != (rb.bg, &rb.covers, &rb.targets) {
                        bad.push(format!("{row}: bg, covers or targets"));
                    }
                    let (ca, cb) = (cells(ra), cells(rb));
                    if ca.len() != cb.len() {
                        bad.push(format!("{row}: widths"));
                        continue;
                    }
                    if ca.iter().any(|c| c.0 == icon) {
                        bad.push(format!("{row}: an awake row with the icon"));
                    }
                    let at: Vec<usize> = cb.iter().enumerate().filter(|(_, c)| c.0 == icon).map(|(x, _)| x).collect();
                    let Some(&i) = at.first() else {
                        if ca != cb {
                            bad.push(format!("{row}: changed with no icon"));
                        }
                        continue;
                    };
                    if at.len() > 1 || cb[i].3 {
                        bad.push(format!("{row}: one quiet icon"));
                    }
                    if let [(_, id)] = rb.covers.as_slice() {
                        *per.entry(id.clone()).or_default() += 1;
                    } else {
                        bad.push(format!("{row}: an icon on a row for no one agent"));
                    }
                    // Right of the icon: as awake (the age, the pad).
                    if ca[i + 1..] != cb[i + 1..] {
                        bad.push(format!("{row}: past the icon"));
                    }
                    // Left of it, only the title's tail gives way: a changed
                    // cell keeps the awake cell's style, or is the icon's
                    // spacer (blank).
                    for (x, (p, q)) in ca[..i].iter().zip(&cb[..i]).enumerate().filter(|(_, (p, q))| p != q) {
                        if q.0 != " " && (p.1, p.2, p.3) != (q.1, q.2, q.3) {
                            bad.push(format!("{row} cell {x}: {p:?} / {q:?}"));
                        }
                    }
                }
                let sleepers: Vec<&String> = b
                    .rows
                    .iter()
                    .filter_map(|r| match r.covers.as_slice() {
                        [(_, id)] if IDLE.contains(&id.as_str()) => Some(id),
                        _ => None,
                    })
                    .collect();
                if m == Mode::Rail {
                    if !per.is_empty() {
                        bad.push(format!("{ctx}: the rail shows nothing"));
                    }
                } else {
                    for id in sleepers {
                        if per.get(id) != Some(&1) {
                            bad.push(format!("{ctx}: {id} shows {:?} icons {:#?}", per.get(id), texts(&b)));
                        }
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // At Mack's usual width (Full 34, the inbox view): the pinned card (@5)
    // and the OPEN band's one-line idle rows show it too.
    let v = built_of(rows(true), ("@2", "main"), "all", "inbox");
    let f = layout(&v, 34, 60, &mode(Mode::Full));
    let with_icon = |id: &str| f.rows.iter().any(|r| matches!(r.covers.as_slice(), [(_, w)] if w == id) && r.text().contains(ASLEEP_ICON));
    for id in IDLE.iter().filter(|id| f.rows.iter().any(|r| matches!(r.covers.as_slice(), [(_, w)] if w == *id))) {
        assert!(with_icon(id), "{id} {:#?}", texts(&f));
    }
    assert!(with_icon("@5") && f.rows.iter().any(|r| r.pinned && r.text().contains(ASLEEP_ICON)), "{:#?}", texts(&f));
}

/// Not a check: with `SIDEBAR_ASLEEP_OUT=<file>`, writes two Full 34-column
/// frames of the inbox fixture (awake, then @4 asleep) in ANSI, for a look
/// (`cargo test --lib -- --ignored asleep::frames`).
#[test]
#[ignore]
fn frames() {
    let Ok(out) = std::env::var("SIDEBAR_ASLEEP_OUT") else { return };
    let (w, h) = (34, 44);
    let frame = |rows: Vec<String>| {
        let v = built_of(rows, ("@2", "main"), "all", "inbox");
        let mut buf = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, w, h));
        crate::sidebar::layout::paint(&layout(&v, w, h, &mode(Mode::Full)), &mut buf);
        crate::sidebar::layout::to_ansi(&buf)
    };
    let one = with(&inbox_rows(), &[("@4", "asleep", "999000 claude sid-z")]);
    std::fs::write(out, format!("{}\x1b[0m\n\n{}\x1b[0m\n", frame(inbox_rows()), frame(one))).unwrap();
}

/// Round 2 (every harness, families): main has @1 a working parent; its
/// children @2 a claude child whose stale turn says running, @3 a codex
/// child whose result is in (`ready`), @4 a born child with nothing
/// finished; @5 a plain codex agent. `asleep`: @2..@5 are asleep.
fn naps(asleep: bool) -> ViewModel {
    let zz = |x: A<'static>, kind: &str, sid: &'static str| {
        if asleep {
            x.with("asleep", &format!("999000 {kind} {sid}"))
        } else {
            x
        }
    };
    let rows = vec![
        a("main", 1, "running", "Lead agent"),
        zz(a("main", 2, "running", "Parser kid").with("child", "@1").with("spawn_id", "s-a").with("spawn_task", "Parser rewrite")
            .with("detail_kind", "run").with("detail", "Bash cargo test"), "claude", "k-2"),
        zz(a("main", 3, "idle", "Docs kid").with("child", "@1").with("spawn_id", "s-b").with("spawn_task", "Docs pass")
            .with("kind", "codex").with("detail_kind", "done").with("detail", "wrote it").with("spawn_result", "ready"), "codex", "k-3"),
        zz(a("main", 4, "idle", "Born kid").with("child", "@1").with("spawn_id", "s-c").with("spawn_task", "Lint pass")
            .with("kind", "opencode"), "opencode", "k-4"),
        zz(a("main", 5, "idle", "Codex agent").with("kind", "codex").with("session_id", "cdx-5"), "codex", "k-5"),
    ];
    view(rows, Some("@1"))
}

/// A sleeping CHILD's kid row (its parent's family open) and its strip pill
/// wear the same quiet icon: in its dim `○`'s place, or before its `✓`
/// (still green: its result is unread); nothing else of the row changes
/// but the state cell. The family chip does not count a sleeping child as
/// working. A sleeping CODEX agent's own row: the icon, its harness logo
/// unchanged.
#[test]
fn a_sleeping_child_and_a_codex_row() {
    let icon = ASLEEP_ICON;
    let (awake, slept) = (naps(false), naps(true));
    // The library says asleep for every kind, children included.
    let all = |v: &ViewModel| v.agents().chain(v.agents().flat_map(|a| a.family())).map(|a| (a.window_id.clone(), a.asleep)).collect::<Vec<_>>();
    for (w, z) in all(&slept) {
        assert_eq!(z, w != "@1", "{w}");
    }
    assert!(all(&awake).iter().all(|(_, z)| !z));
    let open = Opts { kids_open: ["@1"].iter().map(|s| s.to_string()).collect(), ..Opts::default() };
    let (fa, fs) = (layout(&awake, 44, 60, &open), layout(&slept, 44, 60, &open));
    let (ta, ts) = (texts(&fa), texts(&fs));
    assert_eq!(fa.rows.len(), fs.rows.len(), "{ta:#?}\n{ts:#?}");
    // The chip: awake, @2 works (`· 1 working`); asleep, nothing does.
    assert!(ta.iter().any(|l| l.contains("↳ 3 · 1 working")), "{ta:#?}");
    // (The parent's own `⠋ working` word stays: its own turn runs.)
    assert!(ts.iter().any(|l| l.contains("Lead agent ↳ 3 ") && !l.contains("↳ 3 ·")), "{ts:#?}");
    let row_of = |t: &[String], task: &str| t.iter().position(|l| l.contains(task)).unwrap_or_else(|| panic!("{task}: {t:#?}"));
    for (task, want) in [("Parser rewrite", format!("{icon} ")), ("Docs pass", format!("{icon} ✓ ")), ("Lint pass", format!("{icon} "))] {
        let y = row_of(&ts, task);
        assert!(ts[y].contains(&want), "{task}: {:?}", ts[y]);
        assert_eq!(ts[y].matches(icon).count(), 1, "{task}: one icon");
        assert!(!ta[row_of(&ta, task)].contains(icon), "{task} awake");
        // The icon quiet (not bold), the green ✓ kept.
        let r = &fs.rows[y];
        assert!(r.segs.iter().any(|s| s.text == icon && !s.bold && s.fg != Ink::Pal("blue")), "{:?}", r.segs);
        if task == "Docs pass" {
            assert!(r.segs.iter().any(|s| s.text == "✓" && s.fg == Ink::Pal("green")), "{:?}", r.segs);
        }
        // No spinner, no animation on a sleeping child.
        assert!(!r.anim && !SPIN.iter().any(|g| ts[y].contains(g)), "{:?}", ts[y]);
        assert_eq!(dwidth(&r.text()), 44);
    }
    // The strip (short of rows): its pills wear the icon too.
    let fs = layout(&slept, 44, 11, &open);
    let strip = fs.rows.iter().find(|r| r.covers.is_empty() && r.targets.iter().any(|(_, _, t)| matches!(t, Target::Kids(_))));
    let strip = strip.unwrap_or_else(|| panic!("{:#?}", texts(&fs)));
    assert_eq!(strip.text().matches(icon).count(), 3, "{:?}", strip.text());
    // The sleeping codex agent's own card: the icon, and its codex logo.
    let f = layout(&slept, 44, 60, &Opts::default());
    let mine: Vec<&Row> = f.rows.iter().filter(|r| matches!(r.covers.as_slice(), [(_, w)] if w == "@5")).collect();
    assert!(mine.iter().any(|r| r.text().contains(icon)), "{:#?}", texts(&f));
    // (Its harness marks, wherever the frame draws them, are the awake ones.)
    let fa = layout(&awake, 44, 60, &Opts::default());
    for h in ["codex", "claude", "opencode"] {
        let logo = crate::model::Harness::named(h).glyph();
        let n = |f: &Frame| f.rows.iter().map(|r| r.text().matches(logo).count()).sum::<usize>();
        assert_eq!(n(&f), n(&fa), "{h}");
    }
    let logo = crate::model::Harness::named("codex").glyph();
    let fo = layout(&slept, 44, 60, &open);
    assert!(fo.rows[row_of(&texts(&fo), "Docs pass")].text().contains(logo), "the codex child keeps its mark");
}

/// The library's verdict, not the raw marker: a woken agent (live harness)
/// whose marker is not cleared yet is not asleep; a sleeping one's status
/// is plain idle (no new word, no NEEDS YOU), even over a stale `done`.
#[test]
fn asleep_is_the_librarys_idle() {
    let set = [("@4", "asleep", "999000 claude sid-z"), ("@4", "state", "done"), ("@4", "detail_kind", "done")];
    let v = built_of(with(&inbox_rows(), &set), ("@2", "main"), "all", "inbox");
    let a = v.agents().find(|a| a.window_id == "@4").expect("@4");
    assert!(a.asleep && a.cat == Some(crate::model::Cat::Idle), "{:?} {:?}", a.asleep, a.cat);
    assert!(!v.needs.iter().any(|n| n.agent.window_id == "@4"));
}
