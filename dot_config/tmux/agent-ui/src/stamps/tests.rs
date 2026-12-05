//! The stamps store: the file (round trip, junk, a newer version, prune), the
//! pass (record, stand in, a real event, a restart in place, no session id,
//! no entry), the live sync (writes only on a change, the id lookup's
//! pace), and a restore through the bands: old tabs land as old.

use super::*;
use crate::bands::{bands, cards_of, dormant_eligible, unprompted, BandOpts, Kind, View};
use crate::collate::Collator;
use crate::tmux::tests::row;
use crate::view::{BuildArgs, ViewModel};

const NOW: i64 = 10_000_000;
const DAY: i64 = 86_400;
const CLIENT: &str = "/dev/ttys999";

/// A fresh scratch directory under the system temp dir (never ~/.local/state).
fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("agentui-stamps-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn entry(since: Option<i64>, thread_at: Option<i64>, seen: i64) -> Entry {
    Entry { since, thread_at, seen }
}

/// One agent window: (session, index, id, state, since, extra fields).
fn win(s: &str, i: u32, id: &str, st: &str, since: i64, set: &[(&str, String)]) -> String {
    let mut f: Vec<(&str, String)> = vec![("summary", format!("{s} {i}")), ("state", st.into()), ("since", format!("{since} {st}"))];
    f.extend(set.iter().cloned());
    let k = match s {
        "main" => "1",
        "work" => "2",
        _ => "3",
    };
    f.push(("space_index", k.into()));
    let f: Vec<(&str, &str)> = f.iter().map(|(a, b)| (*a, b.as_str())).collect();
    row(s, i, id, &f)
}

/// The snapshot: `rows`, a home per space, the client on `main`.
fn snap(rows: &[String]) -> Snapshot {
    let mut all = rows.to_vec();
    for (k, s) in ["main", "work", "notes"].iter().enumerate() {
        all.push(row(s, 0, &format!("@{}", 900 + k), &[("home", "1"), ("space_index", &(k + 1).to_string())]));
    }
    all.push(format!("\x1fclient\x1f{CLIENT}\x1f@900\x1fmain\x1fon\x1fall"));
    Snapshot::parse(&all.join("\n"))
}

fn view(s: &Snapshot, now: i64) -> ViewModel {
    let c = Collator::new("en_US.UTF-8");
    let mut v = ViewModel::build(s, BuildArgs { client: Some(CLIENT), now: now as f64, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) });
    v.apply_scope(s);
    v
}

fn sids(pairs: &[(&str, &str)]) -> Sessions {
    Sessions { now: pairs.iter().map(|(w, s)| (w.to_string(), s.to_string())).collect(), ..Default::default() }
}

fn open(v: &ViewModel) -> Vec<String> {
    let bs = bands(v, View::Inbox, BandOpts::of(v));
    cards_of(&bs, Kind::Open).iter().map(|c| c.agent.window_id.clone()).collect()
}

fn notes(v: &ViewModel) -> &crate::view::Space {
    v.spaces.iter().find(|sp| sp.name == "notes").unwrap()
}

fn t(n: i64) -> String {
    n.to_string()
}

// ---------------------------------------------------------------- the file

#[test]
fn the_file_round_trips_and_shrugs_off_junk() {
    let mut s = Store::default();
    s.entries.insert("b-2".into(), entry(Some(200), None, 900));
    s.entries.insert("a-1".into(), entry(None, Some(150), 800));
    let text = s.to_json();
    assert_eq!(Store::parse(&text), s);
    assert!(!Store::foreign(&text));
    // Stable bytes: sorted by id.
    assert!(text.find("a-1").unwrap() < text.find("b-2").unwrap());
    assert_eq!(text, s.clone().to_json());
    let d = scratch("file");
    let p = d.join("sub/stamps.json");
    assert_eq!(Store::load(&p), Loaded::Missing);
    s.save(&p).unwrap();
    assert_eq!(Store::load(&p), Loaded::Ours(s.clone()));
    // No temp file left behind.
    assert_eq!(std::fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
    // Corrupt: empty, but ours (the next write repairs it).
    std::fs::write(&p, "{\"stamps\": [ {\"sid\": ").unwrap();
    assert_eq!(Store::load(&p), Loaded::Ours(Store::default()));
    // Junk entries: no id, a bad stamp.
    let j = r#"{"version":1,"stamps":[{"since":5},{"sid":"","since":5},{"sid":"x","since":"soon","thread_at":-3,"seen":7},{"sid":"y","since":9}]}"#;
    let got = Store::parse(j);
    assert_eq!(got.entries.len(), 2);
    assert_eq!(got.entries["x"], entry(None, None, 7));
    assert_eq!(got.entries["y"], entry(Some(9), None, 0));
    assert_eq!(Store::parse("[]"), Store::default());
    assert_eq!(Store::parse(""), Store::default());
    // A newer version's file: not ours. No version at all: ours.
    for f in [r#"{"version":2,"stamps":[]}"#, r#"{"version":"2.0","stamps":[]}"#] {
        std::fs::write(&p, f).unwrap();
        assert_eq!(Store::load(&p), Loaded::Foreign, "{f}");
    }
    assert!(!Store::foreign(r#"{"stamps":[]}"#) && !Store::foreign("junk") && !Store::foreign(r#"{"version":1}"#));
}

/// A newer version's file is left alone: no write, nothing laid over.
#[test]
fn a_newer_file_is_never_overwritten() {
    let d = scratch("foreign");
    let p = d.join("stamps.json");
    let text = r#"{"version":2,"stamps":[{"sid":"c1","since":5}],"more":true}"#;
    std::fs::write(&p, text).unwrap();
    let mut sync = Sync::new(p.clone(), d.join("no-claude"));
    let mut s = snap(&[win("main", 1, "@1", "idle", NOW, &[("kind", "codex".into()), ("session_id", "c1".into())])]);
    sync.tick(&mut s, NOW as f64, &NoProcs);
    assert_eq!((sync.writes, s.windows[0].since_t), (0, Some(NOW)));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
    // `--once` too.
    let mut s = snap(&[win("main", 1, "@1", "idle", NOW, &[("kind", "codex".into()), ("session_id", "c1".into())])]);
    apply_once(Some(&p), &mut s, NOW as f64, &NoProcs);
    assert_eq!(s.windows[0].since_t, Some(NOW));
}

#[test]
fn prune_drops_the_long_unseen_then_the_overflow() {
    let mut s = Store::default();
    s.entries.insert("old".into(), entry(Some(1), None, NOW - KEEP - 1));
    s.entries.insert("edge".into(), entry(Some(1), None, NOW - KEEP));
    s.entries.insert("new".into(), entry(Some(1), None, NOW));
    assert!(s.prune(NOW));
    assert_eq!(s.entries.keys().map(String::as_str).collect::<HashSet<_>>(), HashSet::from(["edge", "new"]));
    assert!(!s.prune(NOW), "nothing more to go");
    let mut big = Store::default();
    for i in 0..(MAX + 5) {
        big.entries.insert(format!("s{i}"), entry(Some(1), None, NOW - i as i64));
    }
    assert!(big.prune(NOW));
    assert_eq!(big.entries.len(), MAX);
    // The least recently seen went: s{MAX}..s{MAX+4}.
    assert!(big.entries.contains_key("s0") && !big.entries.contains_key(&format!("s{MAX}")));
}

// ---------------------------------------------------------------- the pass

/// Recorded from the windows: the state stamp, Mack's last prompt; nothing
/// laid over a window that is its own truth; a window with no session id is
/// neither recorded nor touched.
#[test]
fn a_pass_records_and_leaves_live_windows_alone() {
    let s = snap(&[
        win("main", 1, "@1", "idle", NOW - 100, &[("thread_at", t(NOW - 200))]),
        win("main", 2, "@2", "running", NOW - 50, &[("turn_start", t(NOW - 50)), ("thread_at", t(NOW - 50))]),
        win("main", 3, "@3", "idle", NOW - 70, &[]),
        win("main", 4, "@4", "", 0, &[]), // a shell
    ]);
    let ss = sids(&[("@1", "s1"), ("@2", "s2"), ("@4", "s4")]);
    let mut store = Store::default();
    let (p, changed) = reconcile(&mut store, &s, &ss, true, NOW);
    assert!(changed && p.is_empty());
    assert_eq!(store.entries.len(), 2, "no id (@3), a shell (@4): none");
    assert_eq!(store.entries["s1"], entry(Some(NOW - 100), Some(NOW - 200), NOW));
    assert_eq!(store.entries["s2"], entry(Some(NOW - 50), Some(NOW - 50), NOW));
    // The same windows again: nothing changed, nothing to write.
    let (p, changed) = reconcile(&mut store, &s, &ss, true, NOW + 5);
    assert!(!changed && p.is_empty());
    // Seen refreshed only every SEEN_EVERY.
    let (_, changed) = reconcile(&mut store, &s, &ss, true, NOW + SEEN_EVERY);
    assert!(changed && store.entries["s1"].seen == NOW + SEEN_EVERY);
}

/// After a restore: a new window, the same session, untouched: the stored
/// stamps stand in. A fresh stamp while it stays idle and untouched changes
/// nothing; a real event (it leaves idle) is recorded, as is a touch (a
/// turn, Mack's prompt).
#[test]
fn a_restored_window_gets_its_stamps_back_until_something_happens() {
    let mut store = Store::default();
    store.entries.insert("s1".into(), entry(Some(NOW - 5 * DAY), Some(NOW - 6 * DAY), NOW));
    let r = NOW + 3600;
    let ss = sids(&[("@11", "s1")]);
    let mut s = snap(&[win("main", 1, "@11", "idle", r, &[])]);
    let (p, changed) = reconcile(&mut store, &s, &ss, true, r);
    assert!(!changed, "standing in writes nothing");
    assert_eq!(p["@11"], Patch { since: Some(NOW - 5 * DAY), thread_at: Some(NOW - 6 * DAY) });
    apply(&mut s, &p);
    let w = &s.windows[0];
    assert_eq!((w.since_t, w.thread_at), (Some(NOW - 5 * DAY), Some(NOW - 6 * DAY)));
    assert_eq!(w.since, format!("{r} idle"), "the raw option stays as tmux holds it");
    // Restamped while still idle and untouched: still the stored stamp.
    let s2 = snap(&[win("main", 1, "@11", "idle", r + 50, &[])]);
    let (p, changed) = reconcile(&mut store, &s2, &ss, true, r + 50);
    assert!(!changed && p["@11"].since == Some(NOW - 5 * DAY));
    // A real event: a wake-up turn runs (no turn start, no prompt from Mack).
    let s3 = snap(&[win("main", 1, "@11", "running", r + 60, &[])]);
    let (p, changed) = reconcile(&mut store, &s3, &ss, true, r + 60);
    assert!(changed && p["@11"].since.is_none());
    assert_eq!(store.entries["s1"].since, Some(r + 60));
    assert_eq!(p["@11"].thread_at, Some(NOW - 6 * DAY), "Mack's last prompt still fills in");
    // Back to idle (seen): the run's stamp, the newest it has had.
    let s4 = snap(&[win("main", 1, "@11", "idle", r + 90, &[])]);
    let (p, _) = reconcile(&mut store, &s4, &ss, true, r + 90);
    assert_eq!(p["@11"].since, Some(r + 60));
    // Touched (Mack prompts it): its own stamps, recorded.
    let s5 = snap(&[win("main", 1, "@11", "running", r + 120, &[("turn_start", t(r + 120)), ("thread_at", t(r + 120))])]);
    let (p, _) = reconcile(&mut store, &s5, &ss, true, r + 120);
    assert!(p.is_empty());
    assert_eq!(store.entries["s1"], entry(Some(r + 120), Some(r + 120), NOW));
}

/// agent-refresh restarts a restored tab Mack has not prompted, in place:
/// SessionEnd clears its options (no state for a moment), SessionStart
/// stamps a fresh idle, then agent-refresh puts the old raw options back.
/// The stored stamp survives every step.
#[test]
fn a_restart_in_place_keeps_the_stored_stamp() {
    let mut store = Store::default();
    let old = NOW - 4 * DAY;
    store.entries.insert("s1".into(), entry(Some(old), Some(old), NOW));
    let r = NOW + 3600;
    let ss = sids(&[("@11", "s1")]);
    let steps = [
        win("main", 1, "@11", "idle", r, &[]),              // restored
        row("main", 1, "@11", &[("summary", "main 1")]),     // SessionEnd: cleared
        win("main", 1, "@11", "idle", r + 900, &[]),        // SessionStart: fresh idle
        win("main", 1, "@11", "idle", r, &[]),              // agent-refresh's restore_opts
    ];
    for (n, w) in steps.iter().enumerate() {
        let now = r + 900 + n as i64;
        let (p, _) = reconcile(&mut store, &snap(std::slice::from_ref(w)), &ss, true, now);
        assert_eq!(store.entries["s1"].since, Some(old), "step {n}");
        if n != 1 {
            assert_eq!(p["@11"].since, Some(old), "step {n}");
        }
    }
}

/// A resumed claude reporting a NEW id: the entry under the id it resumed
/// is re-keyed and stands in.
#[test]
fn an_entry_follows_a_resume_to_its_new_id() {
    let mut store = Store::default();
    store.entries.insert("old-1".into(), entry(Some(NOW - DAY), None, NOW));
    let mut ss = sids(&[("@11", "new-1")]);
    ss.resumed.insert("@11".into(), vec!["old-1".into()]);
    let s = snap(&[win("main", 1, "@11", "idle", NOW + 10, &[])]);
    let (p, changed) = reconcile(&mut store, &s, &ss, true, NOW + 10);
    assert!(changed && !store.entries.contains_key("old-1"));
    assert_eq!(p["@11"].since, Some(NOW - DAY));
}

/// No entry: an agent started to RESUME (an old conversation the store
/// never saw) lands OLD once the file exists: a concrete stamp UNKNOWN_AGE
/// before it was first met, remembered (no drift); a fresh agent, or any
/// agent before the file's first write, keeps its own (today's).
#[test]
fn no_entry_lands_old_only_for_a_resume_with_a_file() {
    let s = snap(&[win("main", 1, "@1", "idle", NOW, &[]), win("main", 2, "@2", "idle", NOW, &[])]);
    let mut ss = sids(&[("@1", "resumed"), ("@2", "fresh")]);
    ss.resuming.insert("@1".into());
    let mut store = Store::default();
    let (p, _) = reconcile(&mut store, &s, &ss, false, NOW);
    assert!(p.is_empty(), "no file yet: nothing laid over");
    let mut store = Store::default();
    let (p, changed) = reconcile(&mut store, &s, &ss, true, NOW);
    assert!(changed);
    assert_eq!(p.get("@1").map(|p| p.since), Some(Some(NOW - UNKNOWN_AGE)));
    assert!(!p.contains_key("@2"));
    assert_eq!(store.entries["resumed"].since, Some(NOW - UNKNOWN_AGE));
    assert_eq!(store.entries["fresh"].since, Some(NOW));
    // An hour later: the same stamp (no drift), nothing to write.
    let (p, changed) = reconcile(&mut store, &s, &ss, true, NOW + 3600);
    assert!(!changed);
    assert_eq!(p["@1"].since, Some(NOW - UNKNOWN_AGE));
    // A day later (only `seen` refreshed): still the same stamp.
    let (p, _) = reconcile(&mut store, &s, &ss, true, NOW + DAY);
    assert_eq!(p["@1"].since, Some(NOW - UNKNOWN_AGE));
    // An entry with no state stamp (first met with only a @thread_at) gets
    // the same concrete one when it stands in.
    let mut store = Store::default();
    store.entries.insert("resumed".into(), entry(None, Some(NOW - DAY), NOW));
    let (p, changed) = reconcile(&mut store, &s, &ss, true, NOW);
    assert!(changed && p["@1"].since == Some(NOW - UNKNOWN_AGE));
}

/// Two windows naming one session: the first keeps it (no ping-pong).
#[test]
fn one_window_per_session() {
    let s = snap(&[win("main", 1, "@1", "idle", NOW - 10, &[]), win("main", 2, "@2", "idle", NOW - 20, &[])]);
    let ss = sids(&[("@1", "x"), ("@2", "x")]);
    let mut store = Store::default();
    reconcile(&mut store, &s, &ss, true, NOW);
    assert_eq!(store.entries["x"].since, Some(NOW - 10));
    assert!(!reconcile(&mut store, &s, &ss, true, NOW + 1).1);
}

// ---------------------------------------------------------------- the sync

struct NoProcs;

impl Procs for NoProcs {
    fn alive(&self, _: i32) -> bool {
        false
    }
    fn argv(&self, _: i32) -> Option<Vec<String>> {
        None
    }
    fn children(&self, _: i32) -> Vec<i32> {
        Vec::new()
    }
}

/// Every pid alive, no argv, no children.
struct AllAlive;

impl Procs for AllAlive {
    fn alive(&self, _: i32) -> bool {
        true
    }
    fn argv(&self, _: i32) -> Option<Vec<String>> {
        None
    }
    fn children(&self, _: i32) -> Vec<i32> {
        Vec::new()
    }
}

/// The live sync (codex ids from the snapshot, no claude files): the file
/// made on the first tick, written again only when a stamp changed; a
/// second sync (another sidebar, a restart) reads it back.
#[test]
fn the_sync_writes_only_on_a_change() {
    let d = scratch("sync");
    let p = d.join("stamps.json");
    let mut sync = Sync::new(p.clone(), d.join("no-claude"));
    let codex = |id: &str, sid: &str, since: i64| win("main", 1, id, "idle", since, &[("kind", "codex".into()), ("session_id", sid.into())]);
    for n in 0..3 {
        let mut s = snap(&[codex("@1", "c1", NOW - 100)]);
        sync.tick(&mut s, (NOW + n) as f64, &NoProcs);
        assert_eq!(s.windows[0].since_t, Some(NOW - 100));
    }
    assert_eq!(sync.writes, 1, "once, then nothing changed");
    let Loaded::Ours(back) = Store::load(&p) else { panic!("ours") };
    assert_eq!(back.entries["c1"].since, Some(NOW - 100));
    // A restore: another server, another window, the same session.
    let mut again = Sync::new(p.clone(), d.join("no-claude"));
    let mut s = snap(&[codex("@31", "c1", NOW + 3600)]);
    again.tick(&mut s, (NOW + 3600) as f64, &NoProcs);
    assert_eq!(s.windows[0].since_t, Some(NOW - 100));
    assert_eq!(again.writes, 0);
    // No windows (a failed snapshot): nothing.
    let mut empty = Snapshot::default();
    again.tick(&mut empty, (NOW + 3601) as f64, &NoProcs);
    assert_eq!(again.writes, 0);
}

/// The id lookup's pace: a restored claude's window exists before its
/// session file. While it waits for its id the lookup runs every RETRY (and
/// at once when the session files' folder changes), so its stamp is back
/// within seconds, not EVERY; a window that never gets an id (an opencode
/// without one) stops the fast pace after RETRY_FOR.
#[test]
fn the_lookup_retries_soon_while_a_window_waits_for_its_id() {
    let d = scratch("lookup");
    let claude = d.join("sessions");
    std::fs::create_dir_all(&claude).unwrap();
    let p = d.join("stamps.json");
    let mut store = Store::default();
    store.entries.insert("s1".into(), entry(Some(NOW - 2 * DAY), None, NOW));
    store.save(&p).unwrap();
    let r = (NOW + 3600) as f64;
    let restored = || snap(&[win("main", 1, "@11", "idle", NOW + 3600, &[("pane_flags", "A0%1:4242 ".into())])]);
    let mut sync = Sync::new(p.clone(), claude.clone());
    let mut s = restored();
    sync.tick(&mut s, r, &AllAlive);
    assert_eq!((sync.lookups, s.windows[0].since_t), (1, Some(NOW + 3600)), "no id yet: today's");
    let mut s = restored();
    sync.tick(&mut s, r + 0.5, &AllAlive);
    assert_eq!(sync.lookups, 1, "not before RETRY");
    // Claude writes its session file: the next tick after RETRY finds it.
    let f = obj![("pid", 4242), ("sessionId", "s1"), ("tmux", "main:@11.%1"), ("startedAt", 5)];
    std::fs::write(claude.join("4242.json"), f.to_json()).unwrap();
    let mut s = restored();
    sync.tick(&mut s, r + Sync::RETRY, &AllAlive);
    assert_eq!((sync.lookups, s.windows[0].since_t), (2, Some(NOW - 2 * DAY)));
    // Everyone has an id: back to EVERY.
    let mut s = restored();
    sync.tick(&mut s, r + 2.0 * Sync::RETRY + 0.1, &AllAlive);
    assert_eq!(sync.lookups, 2);
    assert_eq!(s.windows[0].since_t, Some(NOW - 2 * DAY), "the ids found last stay in use");
    // A window that never gets an id: fast for RETRY_FOR, then EVERY.
    let lone = || snap(&[win("main", 2, "@12", "idle", NOW, &[])]);
    let mut sync = Sync::new(p, d.join("empty"));
    let mut n = 0;
    let mut at = r;
    while at < r + Sync::RETRY_FOR {
        sync.tick(&mut lone(), at, &NoProcs);
        n += 1;
        at += Sync::RETRY;
    }
    assert_eq!(sync.lookups, n, "every tick while it waits");
    let before = sync.lookups;
    for k in 0..5 {
        sync.tick(&mut lone(), r + Sync::RETRY_FOR + 1.0 + k as f64 * Sync::RETRY, &NoProcs);
    }
    assert!(sync.lookups - before <= 1, "EVERY's pace after RETRY_FOR: {}", sync.lookups - before);
}

/// With no store file the views are what they were: the first tick records
/// and lays nothing over (both views' bands, the whole view model).
#[test]
fn no_store_file_changes_neither_view() {
    let d = scratch("nofile");
    let rows = [
        win("main", 1, "@1", "idle", NOW - 100, &[("kind", "codex".into()), ("session_id", "c1".into())]),
        win("work", 1, "@2", "done", NOW - 50, &[("kind", "codex".into()), ("session_id", "c2".into())]),
        win("notes", 1, "@3", "idle", NOW - 3 * DAY, &[]),
    ];
    let before = view(&snap(&rows), NOW);
    let mut s = snap(&rows);
    Sync::new(d.join("stamps.json"), d.join("no-claude")).tick(&mut s, NOW as f64, &NoProcs);
    let after = view(&s, NOW);
    assert_eq!(before.to_json().to_json(), after.to_json().to_json());
    for v in [View::Inbox, View::Spaces] {
        assert_eq!(format!("{:?}", bands(&before, v, BandOpts::of(&before))), format!("{:?}", bands(&after, v, BandOpts::of(&after))));
    }
    // `--once` with no file: nothing either.
    let mut s = snap(&rows);
    apply_once(Some(&d.join("missing.json")), &mut s, NOW as f64, &NoProcs);
    assert_eq!(view(&s, NOW).to_json().to_json(), before.to_json().to_json());
}

// ---------------------------------------------------------------- a restore

/// THE RESTORE: the server goes, every agent comes back in a new window
/// (new ids, another order) running the same session, idle with a fresh
/// state stamp and no `@thread_at`. With the store, OPEN keeps its order
/// (newest return first, as before), nothing restored is in NEEDS YOU, a
/// space Mack left days ago is dormant again; a window with no session id
/// keeps today's behaviour; an unknown resumed one sinks to the bottom and,
/// being old, neither keeps its space awake nor stays a full card.
#[test]
fn a_restore_lands_old_tabs_as_old() {
    let before_rows = [
        win("main", 1, "@1", "idle", NOW - 5 * DAY, &[("thread_at", t(NOW - 5 * DAY - 100))]),
        win("main", 2, "@2", "idle", NOW - 600, &[("thread_at", t(NOW - 1200))]),
        win("work", 1, "@3", "idle", NOW - 2 * DAY, &[("thread_at", t(NOW - 2 * DAY))]),
        win("work", 2, "@4", "done", NOW - 300, &[("thread_at", t(NOW - 900)), ("turn_start", t(NOW - 900))]),
        win("notes", 1, "@5", "idle", NOW - 3 * DAY, &[("thread_at", t(NOW - 3 * DAY))]),
        win("main", 3, "@6", "idle", NOW - 60, &[]),
    ];
    let before_sids = sids(&[("@1", "s-old"), ("@2", "s-new"), ("@3", "s-mid"), ("@4", "s-done"), ("@5", "s-notes")]);
    let mut store = Store::default();
    let s = snap(&before_rows);
    reconcile(&mut store, &s, &before_sids, false, NOW);
    let v = view(&s, NOW);
    assert_eq!(open(&v), ["@6", "@2", "@3", "@5", "@1"]);
    assert_eq!(v.needs.iter().map(|n| n.agent.window_id.as_str()).collect::<Vec<_>>(), ["@4"]);

    // The restore, an hour later: SessionStart stamps every one afresh, in
    // restore order. @17 is an old conversation the store never saw (pruned,
    // or never met), resumed into the notes space.
    let r = NOW + 3600;
    let after_rows = [
        win("notes", 1, "@15", "idle", r + 1, &[]),
        win("work", 2, "@14", "idle", r + 2, &[]),
        win("work", 1, "@13", "idle", r + 3, &[]),
        win("main", 3, "@16", "idle", r + 4, &[]),
        win("main", 2, "@12", "idle", r + 5, &[]),
        win("main", 1, "@11", "idle", r + 6, &[]),
        win("notes", 2, "@17", "idle", r + 7, &[]),
    ];
    let mut after_sids =
        sids(&[("@11", "s-old"), ("@12", "s-new"), ("@13", "s-mid"), ("@14", "s-done"), ("@15", "s-notes"), ("@17", "s-unknown")]);
    after_sids.resuming.extend(["@11", "@12", "@13", "@14", "@15", "@17"].map(String::from));
    let now = r + 60;
    // Without the store (today): every restored tab reads as just returned,
    // in restore order, and the notes space is fresh.
    let plain = view(&snap(&after_rows), now);
    assert_eq!(open(&plain), ["@17", "@11", "@12", "@16", "@13", "@14", "@15"]);
    assert!(!dormant_eligible(notes(&plain), BandOpts::of(&plain)));

    let mut s = snap(&after_rows);
    let (p, _) = reconcile(&mut store, &s, &after_sids, true, now);
    apply(&mut s, &p);
    let v = view(&s, now);
    // Same order as before the restore for the same sessions (@2 → @12,
    // @3 → @13, @5 → @15, @1 → @11); the unread reply (@4 → @14) is idle
    // and seen, at its old place by its old stamp; @16 (no session id) is
    // today's; @17 (resumed, never stored) sinks.
    assert_eq!(open(&v), ["@16", "@14", "@12", "@13", "@15", "@11", "@17"]);
    assert!(v.needs.is_empty(), "nothing restored is NEEDS YOU");
    let by = |id: &str| v.agents().find(|a| a.window_id == id).unwrap().clone();
    assert_eq!((by("@11").since, by("@11").age.as_str()), (Some(NOW - 5 * DAY), "5d"));
    assert_eq!(by("@17").since, Some(now - UNKNOWN_AGE));
    assert_eq!(by("@16").since, Some(r + 4));
    // The notes space (Mack last prompted it three days ago; the unknown
    // tab is older still) is dormant again.
    let o = BandOpts::of(&v);
    assert!(dormant_eligible(notes(&v), o));
    // The unknown tab folds as an idle one out of mind: old by its state
    // stamp and by its last prompt (`layout::aged`'s two clocks).
    let u = by("@17");
    assert!(unprompted(u.since, o.now).is_some_and(|q| q >= o.fold_after));
    assert!(unprompted(u.prompted_at(), o.now).is_some_and(|q| q >= o.fold_after));
    // ...and still at +10 days, with nothing new.
    let later = view(&s, now + 10 * DAY);
    assert!(dormant_eligible(notes(&later), BandOpts::of(&later)));
    // The by-space view lists the same agents in the same groups.
    let ids = |v: &ViewModel| -> Vec<(String, Vec<String>)> {
        v.spaces.iter().map(|sp| (sp.name.clone(), sp.agents.iter().map(|a| a.window_id.clone()).collect())).collect()
    };
    assert_eq!(ids(&v), ids(&plain));
}
