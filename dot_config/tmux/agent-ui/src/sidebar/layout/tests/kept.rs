//! The KEPT section (kept.sh, docs/agent-roster.md "Kept tabs"): kept tabs
//! move out of their spaces into a section right under PINNED, in both
//! views and every width; their age slot says how long they have been kept;
//! one kept past `@kept_ask_days` ASKS "still need this?" (highlighted, a
//! click its menu); a pin wins over a keep; the ⌥W digits are the pins'.

use super::inbox::{built_of, inbox_rows, mode};
use super::*;
use crate::bands::{self, BandOpts, View};
use crate::sidebar::layout::Mode;

const DAY: i64 = 86_400;

/// `rows` with `@agent_kept` (and anything else in `set`) set on the windows
/// named.
pub(super) fn with(rows: &[String], set: &[(&str, &str, &str)]) -> Vec<String> {
    rows.iter()
        .map(|r| {
            let mut f: Vec<String> = r.split('\x1f').map(String::from).collect();
            if f.len() == crate::tmux::FIELDS.len() {
                let id = f[2].clone();
                for (_, k, v) in set.iter().filter(|(w, _, _)| id == *w) {
                    let at = crate::tmux::FIELDS.iter().position(|x| x == k).unwrap();
                    f[at] = v.to_string();
                }
            }
            f.join("\x1f")
        })
        .collect()
}

/// The inbox fixture (@5 pinned, ⌥W 1) with @13 (tmux, Weekly Bus Factor)
/// kept a day ago and @21 (school, Todoist CS35L) kept four days ago: it
/// asks (the default, 3 days).
fn kept_rows() -> Vec<String> {
    let (one, four) = ((NOW - DAY).to_string(), (NOW - 4 * DAY).to_string());
    with(&inbox_rows(), &[("@13", "kept", one.as_str()), ("@21", "kept", four.as_str())])
}

fn built(view: &str) -> ViewModel {
    built_of(kept_rows(), ("@2", "main"), "all", view)
}

fn covered(f: &Frame, win: &str) -> usize {
    f.rows.iter().flat_map(|r| &r.covers).filter(|(_, w)| w == win).count()
}

/// KEPT sits right under PINNED (inside the top block, before AGENTS /
/// INBOX), in BOTH views: its header counts the kept tabs and how many ask;
/// the kept tabs are listed there and nowhere else; a normal row says `kept
/// 1d` where the age goes, the asking one is the highlighted two-line form
/// whose clicks open its menu.
#[test]
fn kept_sits_under_pinned_in_both_views() {
    for view in ["spaces", "inbox"] {
        let v = built(view);
        let f = layout(&v, 44, 80, &Opts::default());
        let t = texts(&f);
        let p = find(&f, " PINNED");
        let k = find(&f, " KEPT");
        assert!(p < k && f.pinned.contains(&k) && f.pinned.end <= f.agents.end, "{view}: {t:#?}");
        assert!(t[k].contains("? 1") && t[k].trim_end().ends_with('2'), "{view}: {:?}", t[k]);
        // (Two cards, two lines each, keep order: @21, kept 4 days ago, first.)
        assert_eq!(f.pinned.end, k + 5, "{view}: {t:#?}");
        assert!(t[k + 1].contains("Todoist CS35L") && t[k + 2].contains("still need this?"), "{view}: {t:#?}");
        assert!(t[k + 2].contains("school · kept 4d"), "{view}: {t:#?}");
        assert!(t[k + 3].contains("Weekly Bus Factor") && t[k + 4].contains("tmux · kept 1d"), "{view}: {t:#?}");
        // Nowhere else (but NEEDS YOU, which they are not in).
        for name in ["Weekly Bus Factor", "Todoist CS35L"] {
            assert_eq!(t.iter().filter(|l| l.contains(name)).count(), 1, "{view} {name}: {t:#?}");
        }
        assert_eq!((covered(&f, "@13"), covered(&f, "@21")), (1, 1), "{view}");
        // Clicks: the normal row goes there; the asking one opens its menu.
        assert_eq!(f.rows[k + 3].target_at(6), Some(&Target::Go { win: "@13".into(), session: "tmux".into() }), "{view}");
        for y in [k + 1, k + 2] {
            assert_eq!(f.rows[y].target_at(6), Some(&Target::Kept("@21".into())), "{view} row {y}");
        }
        // The asking row is highlighted: peach rail and question, the back tint.
        assert!(f.rows[k + 1].segs.iter().any(|s| s.text == RAIL && s.fg == Ink::Pal(BACK_HUE)), "{view}");
        assert!(f.rows[k + 2].segs.iter().any(|s| s.text == KEPT_ASK && s.fg == Ink::Pal(BACK_HUE)), "{view}");
        assert_eq!(f.rows[k + 1].bg, f.rows[k + 2].bg, "{view}");
        assert_ne!(f.rows[k + 1].bg, f.rows[k + 3].bg, "{view}: the asking row stands out");
        // No ⌥W digit on a kept card: PINNED's `⌥W 1` is the pin's.
        assert!(t[p].contains("⌥W 1") && !t[p].contains("1-"), "{view}: {:?}", t[p]);
    }
}

/// Every size, both views, every width mode: every row exactly its width,
/// the frame exactly its height, each kept tab stood for exactly once (its
/// row, or a fold / `… N more` line), and, where KEPT is drawn, it comes
/// after PINNED. Somewhere short the cards go to one line: the asking one
/// then says `still need?` beside its title and still opens its menu.
#[test]
fn every_tier_keeps_kept_under_pinned() {
    let mut one_line = false;
    for view in ["spaces", "inbox"] {
        let v = built(view);
        for m in [Mode::Full, Mode::Compact, Mode::Rail] {
            let ws: &[u16] = if m == Mode::Full { &[26, 34, 44] } else { &[12, 6] };
            for &w in ws {
                for h in (6..=80).rev() {
                    let f = layout(&v, w, h, &mode(m));
                    let ctx = format!("{view} {m:?} {w}x{h}");
                    assert_eq!(f.rows.len(), usize::from(h), "{ctx}");
                    for r in &f.rows {
                        assert_eq!(crate::sidebar::layout::width(&r.segs), usize::from(w), "{ctx}");
                    }
                    for win in ["@13", "@21"] {
                        assert!(covered(&f, win) <= 1, "{ctx}: {win} twice");
                    }
                    if h >= 60 {
                        assert_eq!((covered(&f, "@13"), covered(&f, "@21")), (1, 1), "{ctx}");
                        // The asking card opens its menu at every width.
                        assert!(f.rows.iter().flat_map(|r| &r.targets).any(|(_, _, x)| *x == Target::Kept("@21".into())), "{ctx}");
                        assert!(!f.rows.iter().flat_map(|r| &r.targets).any(|(_, _, x)| *x == Target::Kept("@13".into())), "{ctx}");
                    }
                    let t = texts(&f);
                    if m == Mode::Full {
                        if let (Some(p), Some(k)) = (t.iter().position(|l| l.starts_with(" PINNED")), t.iter().position(|l| l.starts_with(" KEPT"))) {
                            assert!(p < k, "{ctx}");
                        }
                        if w == 44 {
                            if let Some(y) = t.iter().position(|l| l.contains("Todoist CS35L")) {
                                if !t.get(y + 1).is_some_and(|l| l.contains(KEPT_ASK)) && t[y].contains(KEPT_ASK_SHORT) {
                                    assert_eq!(f.rows[y].target_at(6), Some(&Target::Kept("@21".into())), "{ctx}");
                                    one_line = true;
                                }
                            }
                        }
                    } else if m == Mode::Compact && w == 12 && h >= 60 {
                        let p = t.iter().position(|l| l.trim_start().starts_with("pinned"));
                        let k = t.iter().position(|l| l.trim_start().starts_with("kept"));
                        assert!(p.is_some() && k.is_some() && p < k, "{ctx}: {t:#?}");
                    }
                }
            }
        }
    }
    assert!(one_line, "some short frame shows the asking card on one line");
}

/// The bands: a by-space and an inbox split put the kept tabs in KEPT (after
/// PINNED), every agent accounted for once.
#[test]
fn the_bands_have_a_kept_band() {
    for (name, view) in [("spaces", View::Spaces), ("inbox", View::Inbox)] {
        let v = built(name).pins_split();
        let bs = bands::bands(&v, view, BandOpts::of(&v));
        bands::accounting(&v, view, &bs).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ids = |k: bands::Kind| bands::cards_of(&bs, k).iter().map(|c| c.agent.window_id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(bands::Kind::Kept), ["@21", "@13"], "{name}");
        assert_eq!(ids(bands::Kind::Pins), ["@5"], "{name}");
        let kinds: Vec<bands::Kind> = bs.iter().map(bands::Band::kind).collect();
        let at = |k| kinds.iter().position(|x| *x == k).unwrap();
        assert_eq!(at(bands::Kind::Kept), at(bands::Kind::Pins) + 1, "{name}");
    }
}

/// A tab is a pin OR kept: a window with both options is a pin (PINNED,
/// its digit), never in KEPT; the digits number the pins alone.
#[test]
fn a_pin_wins_and_the_digits_are_the_pins() {
    let five = (NOW - 5 * DAY).to_string();
    let rows = with(&kept_rows(), &[("@14", "pinned", "200"), ("@14", "kept", five.as_str())]);
    let v = built_of(rows, ("@2", "main"), "all", "spaces");
    let ids = |xs: Vec<&crate::view::Agent>| xs.iter().map(|a| a.window_id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(v.pinned_agents()), ["@5", "@14"]);
    assert_eq!(ids(v.kept_agents()), ["@21", "@13"]);
    let all: Vec<&crate::view::Agent> = v.agents().collect();
    let get = |w: &str| all.iter().find(|a| a.window_id == w).unwrap();
    assert!(get("@14").is_pinned() && !get("@14").is_kept() && !get("@14").kept_asking(NOW as f64, v.kept_ask));
    assert_eq!((get("@5").pin_key, get("@14").pin_key, get("@13").pin_key, get("@21").pin_key), (Some(1), Some(2), None, None));
    let f = layout(&v, 44, 80, &Opts::default());
    let t = texts(&f);
    let k = find(&f, " KEPT");
    assert!(t[..k].iter().any(|l| l.contains("Pause glow dismiss")) && t[find(&f, " PINNED")].contains("⌥W 1-2"), "{t:#?}");
    assert!(!t[k..f.pinned.end].iter().any(|l| l.contains("Pause glow dismiss")), "{t:#?}");
}

/// `@kept_ask_days`: whole days, `0` never asks, junk is the default; a kept
/// tab under the threshold does not ask, one at or past it does.
#[test]
fn the_ask_threshold() {
    use crate::view::{kept_ask_after, KEPT_ASK_DEFAULT};
    assert_eq!((kept_ask_after(""), kept_ask_after("5"), kept_ask_after("0"), kept_ask_after("x"), kept_ask_after("1.5")),
        (KEPT_ASK_DEFAULT, 5 * DAY, 0, KEPT_ASK_DEFAULT, KEPT_ASK_DEFAULT));
    let mut v = built("spaces");
    assert_eq!(v.kept_ask, 3 * DAY);
    let asks = |v: &ViewModel, w: &str| v.agents().find(|a| a.window_id == w).unwrap().kept_asking(NOW as f64, v.kept_ask);
    assert!(!asks(&v, "@13") && asks(&v, "@21"));
    v.kept_ask = 0;
    assert!(!asks(&v, "@21"));
    let t = texts(&layout(&v, 44, 80, &Opts::default()));
    assert!(!t.iter().any(|l| l.contains(KEPT_ASK)) && t.iter().any(|l| l.contains("kept 4d")), "{t:#?}");
}

/// An asking kept card's question is ITS clicks only: a child folded under
/// it (its rows when the family is open, its pill in the strip) still goes
/// to the child.
#[test]
fn an_asking_parents_children_keep_their_clicks() {
    let mut rows = kept_rows();
    let school = [("space_index", "3"), ("space_color", "#f5c2e7")];
    rows.push(super::inbox::ag("school", 3, "@30", "running", "kid of the kept", 60, &[("child", "@21"), school[0], school[1]]));
    let v = built_of(rows, ("@2", "main"), "all", "spaces");
    let kid = Target::Go { win: "@30".into(), session: "school".into() };
    for h in [80, 30, 24] {
        let f = layout(&v, 44, h, &Opts { kids_open: vec!["@21".into()], ..Opts::default() });
        let targets: Vec<&Target> = f.rows.iter().flat_map(|r| r.targets.iter().map(|(_, _, t)| t)).collect();
        assert!(targets.contains(&&Target::Kept("@21".into())), "{h}: {:#?}", texts(&f));
        if h == 80 {
            assert!(targets.contains(&&kid), "{h}: the child's row goes to the child: {:#?}", texts(&f));
        }
        assert!(!f.rows.iter().any(|r| r.covers.iter().any(|(_, w)| w == "@30") && r.targets.iter().all(|(_, _, t)| *t == Target::Kept("@21".into()))
            && r.text().contains("kid of the kept")), "{h}: a child row opens the parent's menu");
    }
}

/// An asking kept agent that ALSO asks a question of its own, or failed
/// (the view's state, agent-status's verdict), keeps its words on the
/// second line: "still need this?" yields; the peach rail stays and the
/// card still opens the menu.
#[test]
fn its_own_ask_or_failure_wins_the_second_line() {
    let four = (NOW - 4 * DAY).to_string();
    for (st, words) in [("needs-input", "Which class?"), ("failed", "3 tests failed")] {
        let mut rows = inbox_rows();
        let school = [("space_index", "3"), ("space_color", "#f5c2e7")];
        let kind = if st == "failed" { "fail" } else { "ask" };
        rows.push(super::inbox::ag("school", 3, "@31", st, "Kept and stuck", 30,
            &[("detail_kind", kind), ("detail", words), ("kept", four.as_str()), school[0], school[1]]));
        let v = built_of(rows, ("@2", "main"), "all", "spaces");
        let f = layout(&v, 44, 80, &Opts::default());
        let t = texts(&f);
        let k = find(&f, " KEPT");
        let y = (k..f.pinned.end).find(|&y| t[y].contains("Kept and stuck")).unwrap_or_else(|| panic!("{st}: {t:#?}"));
        assert!(t[y + 1].contains(words) && !t[y + 1].contains(KEPT_ASK), "{st}: {t:#?}");
        assert!(f.rows[y].segs.iter().any(|s| s.text == RAIL && s.fg == Ink::Pal(BACK_HUE)), "{st}: the peach rail");
        assert_eq!(f.rows[y].target_at(6), Some(&Target::Kept("@31".into())), "{st}");
    }
}
