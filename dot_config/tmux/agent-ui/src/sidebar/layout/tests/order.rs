//! `agent-ui order` ([`crate::sidebar::order`], [`crate::bands::listed`]):
//! the rows the sidebar lists, top to bottom, in both views and every
//! scope, checked against the LAYOUT'S OWN ROWS (each window at the first
//! row whose click goes to it, [`Target::Go`] / [`Target::Shell`], from
//! every row but the dock) at a height where nothing folds.

use super::desk::three;
use super::inbox::{built_of, inbox_rows, mode};
use super::kept::with;
use super::*;
use crate::bands::{listed, Kind as BK};
use crate::sidebar::layout::Mode;
use crate::sidebar::order::{prepare, rows};

/// The window ids `order` prints for `v`, with `bar`'s thresholds.
fn order_of(v: &ViewModel, bar: &Bar) -> Vec<String> {
    let prep = prepare(v);
    rows(&prep, bar).iter().map(|r| r.window_id.to_string()).collect()
}

/// Each window once, at the first row of `f`
/// whose click goes to it (the dock's chips aside).
fn drawn(f: &Frame) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    f.rows
        .iter()
        .enumerate()
        .filter(|(y, _)| !f.dock.contains(y))
        .flat_map(|(_, r)| r.targets.iter())
        .filter_map(|(_, _, t)| match t {
            // (A KEPT card that asks "still need this?" clicks to its menu.)
            Target::Go { win, .. } | Target::Shell { win, .. } | Target::Kept(win) => Some(win.clone()),
            _ => None,
        })
        .filter(|w| seen.insert(w.clone()))
        .collect()
}

/// `order` and the drawn rows agree for `v` (Full and Compact, tall enough
/// that no ladder folds a row), and `order` is `want`.
fn check(v: &ViewModel, bar: Bar, want: &[&str], ctx: &str) {
    check_in(v, bar, want, ctx, &[Mode::Full, Mode::Compact]);
}

fn check_in(v: &ViewModel, bar: Bar, want: &[&str], ctx: &str, modes: &[Mode]) {
    let got = order_of(v, &bar);
    assert_eq!(got, want, "{ctx}: order");
    for &m in modes {
        let f = layout(v, 44, 220, &Opts { bar: bar.clone(), ..mode(m) });
        assert_eq!(drawn(&f), want, "{ctx} {m:?}: the layout's rows {:#?}", texts(&f));
    }
}

/// The inbox: NEEDS YOU (@3), PINNED (@5), WORKING oldest turn first (@11,
/// @2, @12), OPEN newest return first, the shells by space; the scope plays
/// no part.
#[test]
fn inbox_lists_by_state_in_every_scope() {
    let want = ["@3", "@5", "@11", "@2", "@12", "@14", "@22", "@4", "@13", "@21", "@6", "@15"];
    for scope in ["all", "active", "space"] {
        let v = built_of(inbox_rows(), ("@2", "main"), scope, "inbox");
        check(&v, Bar::default(), &want, &format!("inbox {scope}"));
    }
}

/// By space: NEEDS YOU, PINNED, then each space's cards (window order, the
/// asking @3 at its NEEDS YOU row only) and its shells; space scope only
/// the client's space (PINNED and NEEDS YOU are global).
#[test]
fn by_space_lists_space_by_space_in_its_scope() {
    let v = built_of(inbox_rows(), ("@2", "main"), "all", "spaces");
    check(&v, Bar::default(), &["@3", "@5", "@2", "@4", "@6", "@11", "@12", "@13", "@14", "@15", "@21", "@22"], "spaces all");
    let v = built_of(inbox_rows(), ("@12", "tmux"), "space", "spaces");
    check(&v, Bar::default(), &["@3", "@5", "@11", "@12", "@13", "@14", "@15"], "spaces space");
}

/// A DORMANT space (all idle, unprompted past `@space_fold_hours`) is its
/// header alone: none of its cards is a row. Active scope: it goes to the
/// quiet line, also no row. The inbox lists them all the same. (Full's
/// rows: Compact draws a dormant space's agents as one line of pills under
/// its header, which `order` does not walk.)
#[test]
fn dormant_spaces_list_no_rows() {
    let bar = Bar { fold_after: Some(1800), ..Bar::default() };
    let v = built_of(inbox_rows(), ("@2", "main"), "all", "spaces");
    check_in(&v, bar.clone(), &["@3", "@5", "@2", "@4", "@6", "@11", "@12", "@13", "@14", "@15"], "dormant all", &[Mode::Full]);
    let v = built_of(inbox_rows(), ("@2", "main"), "active", "spaces");
    check_in(&v, bar.clone(), &["@3", "@5", "@2", "@4", "@6", "@11", "@12", "@13", "@14", "@15"], "dormant active", &[Mode::Full]);
    let v = built_of(inbox_rows(), ("@2", "main"), "all", "inbox");
    check(&v, bar, &["@3", "@5", "@11", "@2", "@12", "@14", "@22", "@4", "@13", "@21", "@6", "@15"], "dormant inbox");
}

/// PINNED, then KEPT (keep order), then DESK (window order), in both views:
/// out of their spaces and out of WORKING and OPEN.
#[test]
fn pinned_kept_and_desk_come_first() {
    let (one, four) = ((NOW - 86_400).to_string(), (NOW - 4 * 86_400).to_string());
    let rows = with(&three(), &[("@13", "kept", one.as_str()), ("@21", "kept", four.as_str())]);
    let v = built_of(rows.clone(), ("@2", "main"), "all", "inbox");
    let want = ["@3", "@5", "@21", "@13", "@40", "@41", "@42", "@11", "@2", "@12", "@14", "@22", "@4", "@6", "@15"];
    check(&v, Bar::default(), &want, "inbox pinned kept desk");
    let prep = prepare(&v);
    let kinds: Vec<BK> = rows_kinds(&prep);
    assert_eq!(&kinds[..7], &[BK::NeedsYou, BK::Pins, BK::Kept, BK::Kept, BK::Desk, BK::Desk, BK::Desk]);
    let v = built_of(rows, ("@2", "main"), "all", "spaces");
    let want = ["@3", "@5", "@21", "@13", "@40", "@41", "@42", "@2", "@4", "@6", "@11", "@12", "@14", "@15", "@22"];
    check(&v, Bar::default(), &want, "spaces pinned kept desk");
}

fn rows_kinds(prep: &ViewModel) -> Vec<BK> {
    rows(prep, &Bar::default()).iter().map(|r| r.kind).collect()
}

/// No homes, no parked tabs, no hidden session's shells; each window once
/// (a linked window too).
#[test]
fn never_a_home_or_a_parked_tab() {
    let v = built_of(inbox_rows(), ("@1", "main"), "all", "inbox");
    let got = order_of(&v, &Bar::default());
    for id in ["@1", "@10", "@20", "@901"] {
        assert!(!got.iter().any(|g| g == id), "{id} in {got:?}");
    }
    let mut seen = std::collections::HashSet::new();
    assert!(got.iter().all(|g| seen.insert(g.clone())), "{got:?}");
    // (The seam's own word for each band.)
    let prep = prepare(&v);
    let l = listed(&prep, prep.view, crate::bands::BandOpts::of(&prep));
    assert_eq!(l.first().map(|r| r.kind.word()), Some("needs"));
    assert_eq!(l.last().map(|r| r.kind.word()), Some("shell"));
}

/// The KIDS fold under their root's card: no row of their own, except an
/// asking one's NEEDS YOU card (it stands on its root but goes to the
/// CHILD, where the prompt is: that row is the child's). Both views.
#[test]
fn kids_are_rows_only_where_they_ask() {
    let tmux = [("space_index", "2"), ("space_color", "#94e2d5"), ("child", "@12")];
    let mut rows = inbox_rows();
    rows.push(super::inbox::ag("tmux", 7, "@30", "running", "Parser kid", 100, &tmux));
    rows.push(super::inbox::ag("tmux", 8, "@31", "needs-input", "Tests kid", 60, &[tmux[0], tmux[1], tmux[2], ("detail_kind", "ask"), ("detail", "Which?")]));
    for view in ["inbox", "spaces"] {
        let v = built_of(rows.clone(), ("@2", "main"), "all", view);
        let prep = prepare(&v);
        let l = rows_of(&prep);
        assert!(!l.iter().any(|(w, _)| w == "@30"), "{view}: {l:?}");
        assert_eq!(l.iter().filter(|(w, _)| w == "@31").count(), 1, "{view}: {l:?}");
        assert!(l.iter().any(|(w, k)| w == "@31" && *k == BK::NeedsYou), "{view}: {l:?}");
        assert_eq!(l.iter().filter(|(w, _)| w == "@12").count(), 1, "{view}: {l:?}");
        let want: Vec<&str> = l.iter().map(|(w, _)| w.as_str()).collect();
        check_in(&v, Bar::default(), &want, &format!("kids {view}"), &[Mode::Full]);
    }
}

fn rows_of(prep: &ViewModel) -> Vec<(String, BK)> {
    rows(prep, &Bar::default()).iter().map(|r| (r.window_id.to_string(), r.kind)).collect()
}
