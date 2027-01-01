//! THE SHELF ([`super::super::shelf`]): the inbox view's dock lists no
//! space; it shows SETTLE, NEXT, PARKED and CLOSED top to bottom, each gone
//! when empty, THE CORNER on its last line, and it gives way row by row
//! (caps, SETTLE's rows, CLOSED, PARKED, NEXT, the gap) down to one line.
//! The by-space view's dock is untouched.

use super::inbox::{built_of, inbox_rows};
use super::*;
use crate::view::SettleRec;

/// The inbox fixture with everything on the shelf: four agents that said
/// SAFE TO SETTLE (@21 26h idle `settle`, @13 15h `snooze`, @4 14h `park`,
/// @14 15m `settle`) and three that may not be listed though they said it
/// (@5 pinned, @2 working, @3 asking); a kept agent due for its ask (@23:
/// the body asks, the shelf has no line for it); two snoozed tabs and two
/// parked ones; a last close.
fn full_rows() -> Vec<String> {
    let mut rows = inbox_rows();
    let set = |rows: &mut Vec<String>, win: &str, k: &str, v: &str| {
        let i = rows.iter().position(|r| r.split('\x1f').nth(2) == Some(win)).unwrap();
        let mut cells: Vec<String> = rows[i].split('\x1f').map(String::from).collect();
        let at = crate::tmux::FIELDS.iter().position(|f| *f == k).unwrap();
        cells[at] = v.into();
        rows[i] = cells.join("\x1f");
    };
    for (w, v) in [("@21", "settle".to_string()), ("@13", format!("snooze {}", NOW + 86_400)), ("@4", "park".into()), ("@14", "settle".into()),
        ("@5", "settle".into()), ("@2", "settle".into()), ("@3", "park".into())]
    {
        set(&mut rows, w, "settle", &v);
    }
    let school = [("space_index", "3"), ("space_color", "#f5c2e7")];
    let since = format!("{} idle", NOW - 86_400);
    let kept = (NOW - 5 * 86_400).to_string();
    let mut k: Vec<(&str, &str)> = vec![("state", "idle"), ("summary", "Tax forms"), ("since", &since), ("kind", "claude"), ("kept", &kept)];
    k.extend_from_slice(&school);
    rows.push(row("school", 3, "@23", &k));
    let (w1, w2) = ((NOW + 3600).to_string(), (NOW + 7 * 86_400).to_string());
    // (The fixture's clock is day 11 of 1970: `3` is its oldest stash.)
    let (t1, t2) = ((NOW - 86_400).to_string(), "3".to_string());
    rows.push(row("stash", 2, "@902", &[("summary", "x"), ("stash_label", "Westwood apt"), ("stash_ts", "7"), ("stash_wake", &w1)]));
    rows.push(row("stash", 3, "@903", &[("summary", "x"), ("stash_label", "Headshots"), ("stash_ts", "8"), ("stash_wake", &w2)]));
    rows.push(row("stash", 4, "@904", &[("summary", "x"), ("stash_label", "Roth IRA"), ("stash_ts", &t1)]));
    rows.push(row("stash", 5, "@905", &[("summary", "x"), ("stash_label", "UCLA Westwood"), ("stash_ts", &t2)]));
    rows
}

pub(super) fn full_view() -> ViewModel {
    let mut v = built_of(full_rows(), ("@2", "main"), "all", "inbox");
    v.closed = Some(crate::stashed::Closed { id: "1-1".into(), ts: NOW - 7200, title: "Using rmprint".into() });
    v
}

/// The dock's lines (gap and caps aside), as text.
fn shelf_lines(f: &Frame) -> Vec<String> {
    let t = texts(f);
    f.dock.clone().map(|y| t[y].clone()).filter(|l| !l.trim().is_empty() && !l.contains('▄') && !l.contains('▀')).collect()
}

fn line_of(f: &Frame, s: &str) -> usize {
    let t = texts(f);
    f.dock.clone().find(|&y| t[y].contains(s)).unwrap_or_else(|| panic!("{s}: {t:#?}"))
}

/// `@agent_settle`'s forms: settle, park, snooze with its epoch; anything
/// else (a snooze without a usable epoch, extra words, junk) is none.
#[test]
fn settle_recs_parse() {
    let p = SettleRec::parse;
    assert_eq!((p("settle"), p(" park "), p("snooze 1790000000"), p("SNOOZE 5")), (Some(SettleRec::Settle), Some(SettleRec::Park), Some(SettleRec::Snooze(1_790_000_000)), Some(SettleRec::Snooze(5))));
    for bad in ["", "snooze", "snooze soon", "snooze -4", "settle now", "close"] {
        assert_eq!(p(bad), None, "{bad:?}");
    }
}

/// The inbox dock lists no space: no space row, chip or ⌘N click; the
/// classic by-space dock still does.
#[test]
fn the_inbox_dock_lists_no_space() {
    let v = built_of(inbox_rows(), ("@2", "main"), "all", "inbox");
    let f = layout(&v, 44, 60, &Opts::default());
    assert!(f.spaces.is_empty(), "{:?}", f.spaces);
    let t = texts(&f);
    for y in f.dock.clone() {
        assert!(!f.rows[y].targets.iter().any(|x| matches!(x.2, Target::Session(_))), "{y}: {:?}", t[y]);
        assert!(!t[y].contains("PARKED none"), "{t:#?}");
    }
    // The fixture's one parked tab on its line, the keys hint in the corner.
    let last = *f.parked.clone().collect::<Vec<_>>().first().unwrap();
    assert!(t[last].contains("PARKED") && t[last].trim_end().ends_with("⌃S ? keys"), "{t:#?}");
    let s = built_of(inbox_rows(), ("@2", "main"), "all", "spaces");
    let f = layout(&s, 44, 60, &Opts::default());
    assert_eq!(f.spaces.len(), 3, "{:#?}", texts(&f));
}

/// Every block, in order; SETTLE oldest idle first, its recommendation on
/// the right in words, pinned, working and asking agents never listed, the
/// fourth as `+1 more`; the corner on CLOSED.
#[test]
fn a_full_shelf_in_order() {
    let v = full_view();
    let f = layout(&v, 44, 73, &Opts::default());
    let t = texts(&f);
    let ls = shelf_lines(&f);
    let heads: Vec<&str> = ls.iter().filter_map(|l| ["SETTLE", "NEXT", "KEPT", "PARKED", "CLOSED"].into_iter().find(|h| l.trim_start().starts_with(h))).collect();
    // No KEPT line: the kept agent due for its ask is asked in the body.
    assert_eq!(heads, ["SETTLE", "NEXT", "PARKED", "CLOSED"], "{ls:#?}");
    assert!(!ls.iter().any(|l| l.contains("still need")), "{ls:#?}");
    let s = line_of(&f, "SETTLE");
    assert!(t[s].contains(" 4 ") && t[s].trim_end().ends_with("+1 more"), "{:?}", t[s]);
    // Oldest idle first: @21 (26h), @13 (15h), @4 (14h); @14 is the `+1`.
    for (i, (title, rec)) in [("Todoist CS35L", "→ settle"), ("Weekly Bus Factor", "→ snooze"), ("BBG TV feature", "→ park")].into_iter().enumerate() {
        let l = &t[s + 1 + i];
        assert!(l.contains(title) && l.contains(rec), "{i}: {l:?}");
    }
    for never in ["Class planning", "Agent collaboration", "Kua Yu", "Pause glow"] {
        assert!(!ls.iter().any(|l| l.contains(never)), "{never}: {ls:#?}");
    }
    // A SETTLE row goes to its agent.
    assert_eq!(f.rows[s + 1].target_at(20), Some(&Target::Go { win: "@21".into(), session: "school".into() }));
    // NEXT: the soonest snoozed, `+1` for the other; a click: the stash.
    let n = line_of(&f, "NEXT");
    assert!(t[n].contains("Westwood apt") && t[n].contains("+1") && !t[n].contains("Headshots"), "{:?}", t[n]);
    assert_eq!(f.rows[n].target_at(12), Some(&Target::Stash));
    // PARKED: the two parked (not the snoozed), newest then oldest.
    let p = line_of(&f, "PARKED");
    assert!(t[p].contains(" 3 "), "{:?}", t[p]);
    // (Both names whole, or the newest alone: a name is never cut for the
    // other.)
    assert!(t[p].contains("Roth IRA 1d") && !t[p].contains("UCLA") && !t[p].contains('…'), "{:?}", t[p]);
    let wide = texts(&layout(&v, 50, 73, &Opts::default()));
    assert!(wide.iter().any(|l| l.contains("Roth IRA 1d · UCLA Westwood 11d")), "{wide:#?}");
    // (A long one beside a short one: both whole, not an even share each.)
    let mut two = full_view();
    for p in two.parked.iter_mut() {
        p.agent.short_title = if p.agent.short_title == "Roth IRA" { "Fix sleep pane" } else { "Roth" }.into();
    }
    let two = texts(&layout(&two, 44, 73, &Opts::default()));
    let l = two.iter().find(|l| l.contains("PARKED")).unwrap();
    assert!(l.contains("Fix sleep pane") && l.contains("Roth") && !l.contains('…'), "{l:?}");
    assert!(!t[p].contains("Westwood apt"), "snoozed tabs are NEXT's: {:?}", t[p]);
    assert_eq!(f.rows[p].target_at(4), Some(&Target::Stash));
    // CLOSED: ⌘Z's last close and its age, a click opens ⌘Z's backlog
    // picker; the corner's hint keeps its own click.
    let c = line_of(&f, "CLOSED");
    assert!(t[c].contains("Using rmprint · 2h") && t[c].trim_end().ends_with("⌃S ? keys"), "{:?}", t[c]);
    assert_eq!(f.rows[c].target_at(5), Some(&Target::Restore));
    assert_eq!(f.rows[c].target_at(20), Some(&Target::Restore));
    let keys = dwidth(&t[c][..t[c].find("keys").unwrap()]);
    assert_eq!(f.rows[c].target_at(keys as u16), Some(&Target::Keys));
    assert_eq!(f.parked, c..c + 1);
}

/// A message takes the corner of whatever line is last.
#[test]
fn a_message_takes_the_last_lines_corner() {
    let v = full_view();
    let f = layout(&v, 44, 73, &Opts { msg: Some("saved".into()), ..Opts::default() });
    let t = texts(&f);
    let c = line_of(&f, "CLOSED");
    assert!(t[c].trim_end().ends_with("saved") && !t[c].contains("keys"), "{:?}", t[c]);
}

/// A quiet day: no block has anything; the shelf is its one line, empty
/// but for the keys hint, under the master's.
#[test]
fn a_quiet_day_is_one_line() {
    let rows: Vec<String> = inbox_rows().into_iter().filter(|r| !r.starts_with("stash\x1f")).collect();
    let v = built_of(rows, ("@2", "main"), "all", "inbox");
    let f = layout(&v, 44, 60, &Opts::default());
    let ls = shelf_lines(&f);
    assert_eq!(ls.len(), 2, "{ls:#?}");
    assert!(ls[0].trim() == "◆  master" && ls[1].trim() == "⌃S ? keys", "{ls:#?}");
}

/// Shrinking: every row exactly its width, the shelf never more than the
/// rows the body leaves and never under one line, blocks going CLOSED,
/// PARKED, NEXT, SETTLE's header last; at 30 and 24 columns still
/// whole rows.
#[test]
fn the_shelf_gives_way_row_by_row() {
    let v = full_view();
    for w in [44u16, 42, 30, 24] {
        for h in (8..=73u16).rev() {
            let f = layout(&v, w, h, &Opts::default());
            for (y, r) in f.rows.iter().enumerate() {
                assert_eq!(dwidth(&r.text()), usize::from(w), "{w}x{h} row {y}: {:?}", r.text());
            }
            let ls = shelf_lines(&f);
            assert!(!ls.is_empty(), "{w}x{h}");
            let has = |s: &str| ls.iter().any(|l| l.trim_start().starts_with(s));
            // The drop order: a block below is gone before one above it.
            if has("CLOSED") {
                assert!(has("PARKED") && has("NEXT") && has("SETTLE"), "{w}x{h}: {ls:#?}");
            }
            if has("PARKED") {
                assert!(has("NEXT") && has("SETTLE"), "{w}x{h}: {ls:#?}");
            }
        }
    }
    // One line left: SETTLE's header with its letters.
    let f = layout(&v, 44, 8, &Opts::default());
    let ls = shelf_lines(&f);
    assert!(ls.last().is_some_and(|l| l.contains("SETTLE")), "{ls:#?}");
    // With no SETTLE, the one line (under the master's) is NEXT, never an empty line.
    let mut quiet = full_view();
    quiet.spaces.iter_mut().flat_map(|s| s.agents.iter_mut()).for_each(|a| a.settle = None);
    let ls = shelf_lines(&layout(&quiet, 44, 8, &Opts::default()));
    assert!(ls.len() == 2 && ls[1].trim_start().starts_with("NEXT") && ls[1].trim_end().ends_with("⌃S ? keys"), "{ls:#?}");
}

/// A snooze recommendation whose time has come is a plain settle (never
/// "snooze till now"): in `Agent::settles` and on the shelf's row.
#[test]
fn an_expired_snooze_is_a_plain_settle() {
    let mut v = full_view();
    let a = v.spaces.iter_mut().flat_map(|s| s.agents.iter_mut()).find(|a| a.window_id == "@13").unwrap();
    a.settle = Some(SettleRec::Snooze(NOW - 60));
    let a = v.spaces.iter().flat_map(|s| s.agents.iter()).find(|a| a.window_id == "@13").unwrap();
    assert_eq!(a.settles(NOW as f64), Some(SettleRec::Settle));
    assert_eq!(a.settles((NOW - 120) as f64), Some(SettleRec::Snooze(NOW - 60)));
    // The moment itself has come too.
    assert_eq!(a.settles((NOW - 60) as f64), Some(SettleRec::Settle));
    let f = layout(&v, 60, 73, &Opts { now: Some(NOW as f64), ..Opts::default() });
    let t = texts(&f);
    let row = &t[line_of(&f, "Weekly")];
    assert!(row.contains("→ settle") && !row.contains("snooze"), "{row:?}");
}

/// No size panics: the inbox with a full shelf at every width 0..24 and
/// height 0..8 lays out (and paints) whole.
#[test]
fn a_full_shelf_never_panics_when_tiny() {
    let v = full_view();
    for w in 0..24u16 {
        for h in 0..8u16 {
            let f = layout(&v, w, h, &Opts { now: Some(NOW as f64), ..Opts::default() });
            let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
            paint(&f, &mut buf);
        }
    }
}

/// Not a check: writes the full fixture's frames as ANSI (as `sidebar
/// --once` does) into `$SHELF_MOCK_DIR`, for a look at every block at once.
/// `SHELF_MOCK_DIR=… cargo test --lib shelf_mock -- --ignored`.
#[test]
#[ignore]
fn shelf_mock() {
    let Some(dir) = std::env::var_os("SHELF_MOCK_DIR") else { return };
    let v = full_view();
    for (w, h) in [(44u16, 73u16), (44, 40), (30, 40), (44, 24)] {
        let f = layout(&v, w, h, &Opts { now: Some(NOW as f64), ..Opts::default() });
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        paint(&f, &mut buf);
        std::fs::write(std::path::Path::new(&dir).join(format!("fixture-full-{w}x{h}.ansi")), to_ansi(&buf)).unwrap();
    }
}

/// A wide sidebar says `→ snooze till <when>`; the live width drops `till`
/// so the title stays whole; a narrow one says only when (`→ tmrw 8:46`),
/// and under that the row is its title alone.
#[test]
fn the_recommendation_shortens_with_the_width() {
    let v = full_view();
    let snooze = |w: u16| {
        let f = layout(&v, w, 73, &Opts::default());
        texts(&f)[line_of(&f, "Weekly")].clone()
    };
    assert!(snooze(60).contains("→ snooze till "), "{:?}", snooze(60));
    let live = snooze(44);
    assert!(live.contains("Weekly Bus Factor →") || (live.contains("Weekly Bus Factor") && live.contains("→ snooze ") && !live.contains("till")), "{live:?}");
    let narrow = snooze(30);
    assert!(narrow.contains("→ ") && !narrow.contains("till"), "{narrow:?}");
    assert!(!snooze(20).contains("→"), "{:?}", snooze(20));
}
