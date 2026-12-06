//! The bands as data: both views over fixtures, the duplication rule, the
//! Inbox's orders, nothing lost, nothing listed twice, the same order twice.

use super::*;
use crate::collate::Collator;
use crate::menu::letters::Letter;
use crate::tmux::tests::row;
use crate::tmux::Snapshot;
use crate::view::BuildArgs;

const NOW: i64 = 1_000_000;
const CLIENT: &str = "/dev/ttys999";

/// One window: (session, index, state, title) and any other fields.
fn w(s: &str, i: u32, st: &str, set: &[(&str, String)]) -> (String, u32, String, Vec<(String, String)>) {
    let mut v: Vec<(String, String)> = vec![("summary".into(), format!("{s} {i}"))];
    if !st.is_empty() {
        v.push(("state".into(), st.into()));
        v.push(("since".into(), format!("{} {st}", NOW - 60 * i64::from(i))));
    }
    v.extend(set.iter().map(|(k, x)| (k.to_string(), x.clone())));
    (s.into(), i, st.into(), v)
}

type Win = (String, u32, String, Vec<(String, String)>);

/// The snapshot: window ids `@1`... in the order given, each space a
/// `@space_index` by first appearance, a home in each, the client on
/// `here` with `@spaces` on and `@strip_scope` `scope`.
fn snap(ws: &[Win], here: &str, scope: &str) -> Snapshot {
    let mut idx: Vec<String> = Vec::new();
    let mut rows: Vec<String> = Vec::new();
    for (n, (s, i, _, set)) in ws.iter().enumerate() {
        if !idx.contains(s) {
            idx.push(s.clone());
        }
        let k = (idx.iter().position(|x| x == s).unwrap() + 1).to_string();
        let mut f: Vec<(&str, &str)> = set.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        f.push(("space_index", &k));
        rows.push(row(s, *i, &format!("@{}", n + 1), &f));
    }
    for (k, s) in idx.iter().enumerate() {
        rows.push(row(s, 0, &format!("@{}", 900 + k), &[("home", "1"), ("space_index", &(k + 1).to_string())]));
    }
    // Noise: a hidden session and a parked tab are never band members.
    rows.push(row("agents", 1, "@990", &[("state", "failed"), ("summary", "hidden")]));
    rows.push(row("stash", 1, "@991", &[("summary", "x"), ("stash_label", "Parked"), ("stash_ts", "5")]));
    let cur = ws.iter().position(|x| x.0 == here.split(':').next().unwrap() && format!("{}:{}", x.0, x.1) == here).map(|n| format!("@{}", n + 1));
    let session = here.split(':').next().unwrap();
    rows.push(format!("\x1fclient\x1f{CLIENT}\x1f{}\x1f{session}\x1fon\x1f{scope}", cur.unwrap_or_default()));
    Snapshot::parse_at(&rows.join("\n"), NOW)
}

/// The view a renderer lays out: scoped, lettered (`@N` → the Nth letter
/// of the alphabet), kids folded, pins split.
fn prepared(s: &Snapshot) -> ViewModel {
    let c = Collator::new("en_US.UTF-8");
    let args = BuildArgs { client: Some(CLIENT), now: NOW as f64, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) };
    let mut v = ViewModel::build(s, args);
    v.apply_scope(s);
    let letter = |a: &mut Agent| {
        let n = id_num(&a.window_id);
        a.letter = (n < 900).then(|| Letter::Single((b'a' + ((n - 1) % 26) as u8) as char));
    };
    for sp in &mut v.spaces {
        sp.agents.iter_mut().chain(sp.plain.iter_mut()).for_each(letter);
    }
    v.needs.iter_mut().for_each(|n| letter(&mut n.agent));
    let v = if v.has_kids() { v.kids_split() } else { v };
    let v = if v.agents().any(|a| a.is_pinned()) { v.pins_split() } else { v };
    if v.has_desk() { v.desk_split() } else { v }
}

fn ids(cards: &[&Card]) -> Vec<String> {
    cards.iter().map(|c| c.agent.window_id.clone()).collect()
}

fn kinds(bs: &[Band]) -> Vec<Kind> {
    bs.iter().map(Band::kind).collect()
}

/// A busy day over three spaces: every state, a pin that asks, shells.
fn busy() -> Vec<Win> {
    let t = |n: i64| (NOW - n).to_string();
    vec![
        w("main", 1, "failed", &[]),                                                    // @1 needs
        w("main", 2, "running", &[("turn_start".into(), t(300))]),                     // @2
        w("main", 3, "idle", &[]),                                                      // @3
        w("main", 4, "", &[]),                                                          // @4 shell
        w("main", 5, "needs-input", &[("pinned".into(), "10".into())]),                 // @5 pinned, needs
        w("work", 1, "running", &[("turn_start".into(), t(900))]),                     // @6
        w("work", 2, "running", &[]),                                                   // @7 no turn start: since
        w("work", 3, "done", &[]),                                                      // @8 needs
        w("work", 4, "idle", &[("pinned".into(), "5".into())]),                         // @9 pinned
        w("work", 5, "paused", &[]),                                                    // @10
        w("work", 6, "", &[]),                                                          // @11 shell
        w("notes", 1, "idle", &[]),                                                     // @12
        w("notes", 2, "", &[]),                                                         // @13 shell
    ]
}

/// The Spaces view is today's: NEEDS YOU (the view's very list), PINNED
/// (the view's), one band per space of the scope with its agents in window
/// order and its shells, the quiet line, the dock; in every scope.
#[test]
fn spaces_view_is_todays_sections() {
    for scope in ["space", "active", "all"] {
        let s = snap(&busy(), "main:2", scope);
        let v = prepared(&s);
        let bs = bands(&v, View::Spaces, BandOpts::of(&v));
        accounting(&v, View::Spaces, &bs).unwrap_or_else(|e| panic!("{scope}: {e}"));
        let ks = kinds(&bs);
        assert_eq!(ks[..4], [Kind::NeedsYou, Kind::Pins, Kind::Kept, Kind::Desk], "{scope}");
        assert_eq!(ks[ks.len() - 2..], [Kind::Quiet, Kind::Dock], "{scope}");
        assert!(matches!(bs[0], Band::NeedsYou(n) if std::ptr::eq(n, v.needs.as_slice())), "{scope}");
        assert_eq!(ids(&cards_of(&bs, Kind::Pins)), ["@9", "@5"], "{scope}: pin order (@agent_pinned)");
        let spaces: Vec<&str> = space_bands(&bs).iter().map(|b| b.space.name.as_str()).collect();
        let want: Vec<&str> = if scope == "space" { vec!["main"] } else { vec!["main", "work", "notes"] };
        assert_eq!(spaces, want, "{scope}");
        for b in space_bands(&bs) {
            let agents: Vec<&str> = b.space.agents.iter().map(|a| a.window_id.as_str()).collect();
            assert_eq!(b.cards.iter().map(|c| c.agent.window_id.as_str()).collect::<Vec<_>>(), agents);
            assert!(b.cards.iter().chain(&b.shells).all(|c| c.space.is_some_and(|sp| std::ptr::eq(sp, b.space))));
        }
        let main = space_bands(&bs)[0];
        assert_eq!(main.cards.iter().map(|c| c.agent.window_id.as_str()).collect::<Vec<_>>(), ["@1", "@2", "@3"]);
        assert_eq!(main.shells.iter().map(|c| c.agent.window_id.as_str()).collect::<Vec<_>>(), ["@4"]);
        let Band::Dock { spaces, parked } = bs.last().unwrap() else { panic!() };
        assert_eq!(spaces.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["main", "work", "notes"]);
        assert_eq!(parked.len(), 1);
    }
}

/// THE DUPLICATION RULE in Spaces: an asking agent is in NEEDS YOU and at
/// its place (its space's card, or its pin), the card saying so; a pin is
/// nowhere else; a card not in NEEDS YOU says so too.
#[test]
fn spaces_view_repeats_needs_at_their_place() {
    let s = snap(&busy(), "main:2", "all");
    let v = prepared(&s);
    let bs = bands(&v, View::Spaces, BandOpts::of(&v));
    let need = |id: &str| v.needs.iter().position(|n| n.via.is_none() && n.agent.window_id == id);
    let all: Vec<&Card> = bs.iter().flat_map(Band::cards).collect();
    for id in ["@1", "@8", "@5"] {
        let at: Vec<&&Card> = all.iter().filter(|c| c.agent.window_id == id).collect();
        assert_eq!(at.len(), 1, "{id}: one place");
        assert!(need(id).is_some() && at[0].need == need(id), "{id}: also in NEEDS YOU, and says so");
    }
    assert!(cards_of(&bs, Kind::Pins).iter().any(|c| c.agent.window_id == "@5" && c.need.is_some()));
    assert!(all.iter().filter(|c| !["@1", "@8", "@5"].contains(&c.agent.window_id.as_str())).all(|c| c.need.is_none()));
    for b in space_bands(&bs) {
        assert!(b.cards.iter().all(|c| !c.agent.is_pinned()), "a pin is in PINNED only");
    }
}

/// The Inbox: PINNED, NEEDS YOU, WORKING, OPEN, the shells, the dock, over
/// every space whatever the scope; each agent at exactly one place by its
/// state (an asking one's place is NEEDS YOU, a pin's PINNED); WORKING by
/// when its turn began (`@agent_turn_start`, else the state stamp), OPEN
/// newest return first, the shells by space then window.
#[test]
fn inbox_places_every_agent_by_state() {
    for scope in ["space", "active", "all"] {
        let s = snap(&busy(), "main:2", scope);
        let v = prepared(&s);
        let bs = bands(&v, View::Inbox, BandOpts::of(&v));
        accounting(&v, View::Inbox, &bs).unwrap_or_else(|e| panic!("{scope}: {e}"));
        assert_eq!(kinds(&bs), [Kind::Pins, Kind::Kept, Kind::NeedsYou, Kind::Desk, Kind::Working, Kind::Open, Kind::Shells, Kind::Dock], "{scope}");
        assert!(cards_of(&bs, Kind::Desk).is_empty(), "{scope}: no desk tab here");
        assert!(matches!(bs[2], Band::NeedsYou(n) if std::ptr::eq(n, v.needs.as_slice())));
        assert_eq!(ids(&cards_of(&bs, Kind::Pins)), ["@9", "@5"]);
        // @6's turn began 900 s ago, @7's (no turn start) at its state stamp
        // 120 s ago; @2's 300 s ago and @10 paused (a held turn, its state
        // stamp) 300 s ago too: a tie, by letter (`b` before `j`).
        assert_eq!(ids(&cards_of(&bs, Kind::Working)), ["@6", "@2", "@10", "@7"], "{scope}");
        // Newest return first: @3 (180 s ago), @12 (60 s ago) → @12, @3.
        assert_eq!(ids(&cards_of(&bs, Kind::Open)), ["@12", "@3"], "{scope}");
        assert_eq!(ids(&cards_of(&bs, Kind::Shells)), ["@4", "@11", "@13"], "{scope}");
        // Every Inbox card carries its space (name + colour).
        for k in [Kind::Pins, Kind::Working, Kind::Open, Kind::Shells] {
            for c in cards_of(&bs, k) {
                assert_eq!(c.space.map(|sp| sp.name.as_str()), Some(c.agent.session.as_str()), "{k:?} {}", c.agent.window_id);
            }
        }
        // The asking ones: NEEDS YOU is their place; the pinned asker stays
        // a pin too.
        let placed: Vec<String> = bs.iter().flat_map(Band::cards).map(|c| c.agent.window_id.clone()).collect();
        assert!(!placed.contains(&"@1".to_string()) && !placed.contains(&"@8".to_string()));
        assert_eq!(placed.iter().filter(|x| *x == "@5").count(), 1);
    }
}

/// Ties: the same turn start (WORKING) or the same return (OPEN) order by
/// letter, then window id; no stamp at all goes last.
#[test]
fn inbox_ties_go_by_letter() {
    let t = (NOW - 100).to_string();
    let same = format!("{} idle", NOW - 50);
    let ws = vec![
        w("main", 1, "running", &[("turn_start".into(), t.clone())]), // @1 a
        w("main", 2, "running", &[("turn_start".into(), t.clone())]), // @2 b
        w("main", 3, "idle", &[("since".into(), same.clone())]),      // @3 c
        w("main", 4, "idle", &[("since".into(), same)]),              // @4 d
        w("main", 5, "idle", &[("since".into(), String::new())]),    // @5 e: no stamp
        w("main", 6, "running", &[("since".into(), String::new())]), // @6 f: no stamp
        // @7 g: a turn start of 0 is unset: its state stamp (50 s ago) counts.
        w("main", 7, "running", &[("turn_start".into(), "0".into()), ("since".into(), format!("{} running", NOW - 50))]),
    ];
    let s = snap(&ws, "main:1", "all");
    let mut v = prepared(&s);
    // Letters against window order: @2 holds `a`, @1 `b`; @4 `c`, @3 `d`.
    let swap = [("@1", 'b'), ("@2", 'a'), ("@3", 'd'), ("@4", 'c')];
    for a in v.spaces.iter_mut().flat_map(|sp| sp.agents.iter_mut()) {
        if let Some((_, l)) = swap.iter().find(|(id, _)| *id == a.window_id) {
            a.letter = Some(Letter::Single(*l));
        }
    }
    let bs = bands(&v, View::Inbox, BandOpts::of(&v));
    assert_eq!(ids(&cards_of(&bs, Kind::Working)), ["@2", "@1", "@7", "@6"]);
    assert_eq!(ids(&cards_of(&bs, Kind::Open)), ["@4", "@3", "@5"]);
}

/// Nothing changes, nothing moves: the same snapshot gives the same bands,
/// later on the clock too (no order reads the clock); and a finished turn
/// moves only its own card (from WORKING to OPEN), the rest keep their order.
#[test]
fn bands_are_stable() {
    let s = snap(&busy(), "main:2", "all");
    let v = prepared(&s);
    let order = |v: &ViewModel, view: View| -> Vec<(Kind, Vec<String>)> {
        bands(v, view, BandOpts::of(v)).iter().map(|b| (b.kind(), b.cards().iter().map(|c| c.agent.window_id.clone()).collect())).collect()
    };
    for view in [View::Inbox, View::Spaces] {
        assert_eq!(order(&v, view), order(&v, view));
        let mut later = v.clone();
        later.now += 3600.0;
        assert_eq!(order(&v, view), order(&later, view), "{view:?}");
    }
    // @2 finishes (idle now): it leaves WORKING; the others hold still.
    let mut ws = busy();
    ws[1] = w("main", 2, "idle", &[("since".into(), format!("{NOW} idle"))]);
    let v2 = prepared(&snap(&ws, "main:2", "all"));
    let bs = bands(&v2, View::Inbox, BandOpts::of(&v2));
    assert_eq!(ids(&cards_of(&bs, Kind::Working)), ["@6", "@10", "@7"], "the others hold their order");
    assert_eq!(ids(&cards_of(&bs, Kind::Open)), ["@2", "@12", "@3"]);
}

/// A window linked into two spaces is one Inbox row (its copy in the
/// client's session), two space cards in Spaces (one per group, as today).
#[test]
fn a_linked_window_is_one_inbox_row() {
    // @6's window linked into `notes` too: a second row, same window id,
    // listed in `notes` before `work`'s copy.
    let link = row("notes", 7, "@6", &[("state", "running"), ("summary", "work 1"), ("space_index", "3"), ("since", "999000 running")]);
    let mut rows = Vec::new();
    for (n, (sn, i, _, set)) in busy().iter().enumerate() {
        let mut f: Vec<(&str, &str)> = set.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let idx = match sn.as_str() { "main" => "1", "work" => "2", _ => "3" };
        f.push(("space_index", idx));
        rows.push(row(sn, *i, &format!("@{}", n + 1), &f));
    }
    rows.push(link);
    rows.push(format!("\x1fclient\x1f{CLIENT}\x1f@6\x1fwork\x1fon\x1fall"));
    let s = Snapshot::parse_at(&rows.join("\n"), NOW);
    let v = prepared(&s);
    let inbox = bands(&v, View::Inbox, BandOpts::of(&v));
    accounting(&v, View::Inbox, &inbox).unwrap();
    let hits: Vec<&Card> = cards_of(&inbox, Kind::Working).into_iter().filter(|c| c.agent.window_id == "@6").collect();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].agent.session, "work", "the client's session's copy");
    let spaces = bands(&v, View::Spaces, BandOpts::of(&v));
    accounting(&v, View::Spaces, &spaces).unwrap();
    let copies = spaces.iter().flat_map(Band::cards).filter(|c| c.agent.window_id == "@6").count();
    assert_eq!(copies, 2);
}

/// Active scope: a dormant space is the quiet line's, its agents and
/// shells behind it; never a band of its own.
#[test]
fn active_scope_counts_dormant_spaces_on_the_quiet_line() {
    let old = (NOW - 10 * 3600).to_string();
    let since = format!("{old} idle");
    let ws = vec![
        w("main", 1, "running", &[]),
        w("naps", 1, "idle", &[("since".into(), since.clone()), ("thread_at".into(), old.clone())]),
        w("naps", 2, "idle", &[("since".into(), since), ("thread_at".into(), old)]),
        w("naps", 3, "", &[]),
    ];
    let s = snap(&ws, "main:1", "active");
    let v = prepared(&s);
    let bs = bands(&v, View::Spaces, BandOpts::of(&v));
    accounting(&v, View::Spaces, &bs).unwrap();
    assert_eq!(space_bands(&bs).iter().map(|b| b.space.name.as_str()).collect::<Vec<_>>(), ["main"]);
    assert_eq!(quiet_spaces(&bs).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["naps"]);
    // In all scope it is a band, folded.
    let s = snap(&ws, "main:1", "all");
    let v = prepared(&s);
    let bs = bands(&v, View::Spaces, BandOpts::of(&v));
    let naps = space_bands(&bs).into_iter().find(|b| b.space.name == "naps").unwrap();
    assert!(naps.dormant && naps.cards.len() == 2 && naps.shells.len() == 1);
    // The Inbox has no dormancy: they are OPEN.
    let bs = bands(&v, View::Inbox, BandOpts::of(&v));
    assert_eq!(ids(&cards_of(&bs, Kind::Open)), ["@2", "@3"]);
}

/// A view not pin-split (prefix v's selection): no PINNED, every pin at its
/// state's or space's place; the accounting holds there too.
#[test]
fn an_unsplit_view_has_no_pins_band() {
    let s = snap(&busy(), "main:2", "all");
    let c = Collator::new("en_US.UTF-8");
    let args = BuildArgs { client: Some(CLIENT), now: NOW as f64, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) };
    let mut v = ViewModel::build(&s, args);
    v.apply_scope(&s);
    for view in [View::Spaces, View::Inbox] {
        let bs = bands(&v, view, BandOpts::of(&v));
        accounting(&v, view, &bs).unwrap_or_else(|e| panic!("{view:?}: {e}"));
        assert!(cards_of(&bs, Kind::Pins).is_empty());
    }
    let bs = bands(&v, View::Inbox, BandOpts::of(&v));
    assert!(ids(&cards_of(&bs, Kind::Open)).contains(&"@9".to_string()));
}

/// The accounting helper catches a lost card, a card twice, and a card
/// that hides its NEEDS YOU entry.
#[test]
fn accounting_catches_what_goes_wrong() {
    let s = snap(&busy(), "main:2", "all");
    let v = prepared(&s);
    for view in [View::Spaces, View::Inbox] {
        let bs = bands(&v, view, BandOpts::of(&v));
        // Lost: the last card of the first band with one.
        let mut lost = bs.clone();
        let pins = lost.iter_mut().find_map(|b| if let Band::Pins(p) = b { Some(p) } else { None }).unwrap();
        pins.pop();
        assert!(accounting(&v, view, &lost).is_err(), "{view:?}: lost");
        // Twice: a pin again at the end of the pins.
        let mut twice = bs.clone();
        let pins = twice.iter_mut().find_map(|b| if let Band::Pins(p) = b { Some(p) } else { None }).unwrap();
        pins.push(pins[0]);
        assert!(accounting(&v, view, &twice).is_err(), "{view:?}: twice");
        // A need hidden.
        let mut hid = bs.clone();
        let pins = hid.iter_mut().find_map(|b| if let Band::Pins(p) = b { Some(p) } else { None }).unwrap();
        pins.iter_mut().for_each(|c| c.need = None);
        assert!(accounting(&v, view, &hid).is_err(), "{view:?}: need");
    }
}
