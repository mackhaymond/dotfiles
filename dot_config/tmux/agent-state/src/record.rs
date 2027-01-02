//! WindowRow + HarnessRec + pause files -> [`Record`] (contract section 2):
//! pure, no I/O. One Record per window. `build` fills everything a window's
//! own inputs decide; `kids` and `family` come from family.rs and
//! [`apply_kids`] (which also finishes `work.own` / `work.out`, the [A4]
//! terms that need kid counts); `v` comes from verdict.rs.
//!
//! The shapes here are FINAL (section 2 rules: step 2 only changes how
//! input.rs fills them). Every field is in the JSON (section 6) under its
//! section 2.3 name, sub-structs nested (`turn: {...}`), and reachable by
//! `get --field` with its dotted path.
//!
//! OWNER: A.

use crate::files::PauseFiles;
use crate::harness::HarnessRec;
use crate::input::{digits, real_id, WindowRow};
use crate::json::Value;
use crate::verdict::Verdicts;

/// Approximation tags (section 2 rules: "Fields marked [A1]..[A4] are
/// step-1 approximations; each record lists the ones that fired in
/// `approx`"). Pushed as these exact strings.
pub const A1: &str = "A1";
pub const A2: &str = "A2";
pub const A3: &str = "A3";
pub const A4: &str = "A4";
/// A gate answered: Claude went busy after it, its next hook still to come.
pub const A5: &str = "A5";
/// A turn stopped with no Stop (Esc): Claude went idle under `running`.
pub const A6: &str = "A6";

/// STOP SETTLE (2026-12-08, Mack: a subagent finishes, its hand-back lands
/// in the chat, the turn ends "for a very brief moment" and the tab flashes
/// NEEDS YOU / done before going back to working). A Stop's own verdict
/// that the agent is NOT finished stands for this many seconds after TE,
/// until the slower signals that confirm it have landed:
///
/// - QUEUED: the Stop saw a prompt still waiting in Claude's queue
///   (`@agent_turn_next` names this TE). Claude starts that turn at once
///   (measured over 7 days of transcripts: 119 of 128 such Stops, the next
///   turn 0.01-2 s later), but its UserPromptSubmit lands ~0.3 s after the
///   Stop, or never (a prompt Mack queued mid-turn ran its hook when he
///   queued it), and the detectors had already counted the queued
///   <task-notification> as finished. The turn reads open.
/// - HELD: the Stop held `running` for background work (`@agent_bg_owner`,
///   written only by a held Stop) before the watcher's gear says so: for a
///   background task the gear is asked only once Claude's session reads
///   idle, a tick (1 s) and an agent-bg-pending fork after the Stop. The
///   work reads out (`work.own`).
///
/// Both end by themselves: within the window the next turn's own events (or
/// Claude's fresh busy, [A1]'s 3 s rule) or the watcher's gear take over.
/// The cost: a Stop whose verdict was wrong (a queued item that never runs:
/// 9 of 128 over the same 7 days; work that drained within the window)
/// shows its finish up to this long (plus the publisher's 2 s backstop)
/// later. A Stop that said "finished" is never delayed.
pub const STOP_SETTLE: i64 = 5;

/// Which STOP SETTLE term holds a record (NOT in the JSON; the `why`s say).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Settle {
    #[default]
    None,
    /// The next turn is queued: `turn.open`.
    Queued,
    /// A Stop held for background work the gear has not lit yet: `work.own`.
    Held,
}

/// One window's record (section 2.3).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    // --- Identity and joins ---------------------------------------------
    /// `@N`, the key.
    pub window_id: String,
    pub session: String,
    pub window_index: i64,
    pub linked: u32,
    /// `@space_hidden` non-empty, not 0.
    pub hidden: bool,
    /// A space's home (`@space_home`).
    pub home: bool,
    /// `H.tmux` pane if it is in the window, else the active non-dashboard pane.
    pub pane_id: Option<String>,
    pub pane_pid: Option<i32>,
    /// `H.pid`; null without H.
    pub pid: Option<i32>,
    /// `@agent_session_id`, else `H.sessionId`.
    pub agent_session_id: Option<String>,
    /// `@agent_kind` (`claude|codex|opencode|grok|copilot|agy`).
    pub kind: String,
    /// `@agent_harness` else kind.
    pub harness: String,
    /// `@agent_summary` else `window_name`.
    pub label: String,
    /// H: `kill(H.pid,0)` (0/EPERM true, ESRCH false); else null [A4].
    pub alive: Option<bool>,
    /// `{status, status_at_ms, source:"claude-session"}` from H.
    pub harness_record: Option<HarnessInfo>,
    /// `@agent_state` verbatim.
    pub legacy_state: String,
    // --- Turn / ask / work / kids / family / pause / limit ---------------
    pub turn: Turn,
    /// Null when no open question / permission / agent-needs-you.
    pub ask: Option<Ask>,
    pub work: Work,
    pub kids: Kids,
    pub family: Family,
    pub pause: Pause,
    pub limit: Option<Limit>,
    // --- Bookkeeping ------------------------------------------------------
    /// `@agent_since` epoch (null when unset / unparseable).
    pub since: Option<i64>,
    pub detail: Detail,
    /// Raw `@agent_progress`.
    pub progress: String,
    /// Raw `@agent_progress_eta`: the report's ETR as a deadline (unix
    /// seconds; empty: no ETR).
    pub progress_eta: String,
    /// `@agent_key`.
    pub key: String,
    /// `@agent_slot`.
    pub slot: String,
    /// `@agent_seen_at` epoch.
    pub seen_at: Option<i64>,
    /// `@agent_asleep`: agent-sleep.sh ended this tab's agent process (the
    /// pane shows the sleep viewer until it is woken); null when unset. The
    /// marker as written: whether it still holds (no live harness answers)
    /// is `v.asleep` ([`crate::verdict::asleep_dormant`]).
    pub asleep: Option<Asleep>,
    /// NOT in the JSON (`v.asleep.why` says it): for a marked window of a
    /// kind with no session file (everything but claude/abby), the
    /// foreground command of the agent's pane when it is neither a shell nor
    /// the sleep viewer ([`WindowRow::foreign_fg`]): its harness is back, the marker
    /// is a leftover. None otherwise.
    pub fg: Option<String>,
    /// The [A1]..[A4] approximations that fired ([`A1`]..[`A4`]).
    pub approx: Vec<String>,
    /// Section 3.
    pub v: Verdicts,
    /// NOT in the JSON: the window has a record (section 2: non-empty
    /// `@agent_state`, `@agent_kind`, `@agent_parent` or `@agent_spawn_id`).
    /// False = a plain shell: `show == ""`, `get` exits 1, `list` skips it
    /// without `--all`.
    pub tracked: bool,
    /// NOT in the JSON: Claude's own `busy` counts as work (`work.own`'s
    /// Claude term). A busy status stamped before the last Stop is stale
    /// within A1's 3 s window (8.1 case 7): it is fresh when there is no
    /// TE, when `H.status_at_ms > TE.epoch*1000`, or when `now - TE.epoch
    /// >= 3`, the same test as [A1].
    pub h_busy_fresh: bool,
    /// NOT in the JSON: an ask Mack has looked at and not answered
    /// (`@agent_ask_open`, set by the look that ended it, unset by his next
    /// prompt). Not an `ask`: the tab is what it is (working, idle), drawn in
    /// the ask's yellow, never in NEEDS YOU.
    pub owed: bool,
    /// NOT in the JSON: a STOP SETTLE term holds this record ([`STOP_SETTLE`]).
    pub settle: Settle,
}

/// `asleep` (section 2.3): the `@agent_asleep` marker, `"<epoch> <kind> <sid>"`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Asleep {
    /// When it was put to sleep (0 when the marker's epoch did not parse).
    pub since: i64,
    /// The marker's kind (closed-tabs.sh's tool name: `claude`, `abby`,
    /// `codex`, ...; "" when missing). The record's own `kind` / `harness`
    /// stay the window options'.
    pub kind: String,
    /// The session the wake resumes ("" when the marker had none).
    pub sid: String,
}

/// `harness_record` (section 2.3).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HarnessInfo {
    /// `busy|idle|waiting` as written.
    pub status: String,
    pub status_at_ms: Option<i64>,
    /// `"claude-session"` (a Claude session file) or `"codex-rollout"` (a
    /// codex record, its status from the rollout).
    pub source: String,
}

/// `turn`: the main agent's turn. Never `needs-input` (asks are an overlay).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Turn {
    /// The main agent's turn has not ended (a gate inside it counts as open).
    pub open: bool,
    pub state: TurnState,
    /// A finished turn Mack has seen.
    pub seen: bool,
    /// `TO.id`.
    pub id: Option<String>,
    /// `TS`.
    pub start: Option<i64>,
    /// `TE.epoch` when closed.
    pub end: Option<i64>,
    /// `TE.verdict` when closed: `loud|quiet|paused|failed|limited` as written.
    pub result: Option<String>,
    pub origin: Origin,
}

/// `turn.state`: `idle|running|done|failed|paused`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurnState {
    #[default]
    Idle,
    Running,
    Done,
    Failed,
    Paused,
}

impl TurnState {
    pub fn as_str(self) -> &'static str {
        match self {
            TurnState::Idle => "idle",
            TurnState::Running => "running",
            TurnState::Done => "done",
            TurnState::Failed => "failed",
            TurnState::Paused => "paused",
        }
    }
}

/// `turn.origin`: `mack|agent|unknown` (`TO.who`: `user`->mack, `agent`->agent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Origin {
    Mack,
    Agent,
    #[default]
    Unknown,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Mack => "mack",
            Origin::Agent => "agent",
            Origin::Unknown => "unknown",
        }
    }
}

/// `ask`: an open question, permission or agent-needs-you, over any turn state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ask {
    pub kind: AskKind,
    /// `@agent_ask_from` (`main` or a subagent id), else "".
    pub from: String,
    pub raised: AskRaised,
    /// `@agent_detail` (A3: `"waiting (no hook)"`).
    pub detail: String,
    /// The idle+pending form -> true; else `@agent_seen_at >= since`.
    pub seen: bool,
    /// `since` (section 2.3 says int; null when `@agent_since` is unset).
    pub since: Option<i64>,
}

/// `ask.kind`: `perm|ask|note` (`@agent_detail_kind` if one of those, else perm).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AskKind {
    #[default]
    Perm,
    Ask,
    Note,
}

impl AskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AskKind::Perm => "perm",
            AskKind::Ask => "ask",
            AskKind::Note => "note",
        }
    }
}

/// `ask.raised`: `gate|needs-you|harness` (`needs-you` if `@agent_ask_bg`;
/// `harness` for A3; else `gate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AskRaised {
    #[default]
    Gate,
    NeedsYou,
    Harness,
}

impl AskRaised {
    pub fn as_str(self) -> &'static str {
        match self {
            AskRaised::Gate => "gate",
            AskRaised::NeedsYou => "needs-you",
            AskRaised::Harness => "harness",
        }
    }
}

/// `work`: what is out besides the turn itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Work {
    /// The watcher's gear, raw: `@agent_workflow != ""`.
    pub gear: bool,
    /// The agent's OWN background work is out: `(kind==claude && !turn.open
    /// && H.status==busy)` or `(gear && kids.running+kids.asking+kids.paused
    /// == 0)` [A4]. Final only after [`apply_kids`].
    pub own: bool,
    /// Driving an app now: `@agent_cua != "" && turn.open`.
    pub cua_live: bool,
    /// The 60 s cua linger, raw (display only): `@agent_cua != ""`.
    pub cua_tail: bool,
    /// `own || kids.running > 0 || kids.asking > 0`. Final only after
    /// [`apply_kids`].
    pub out: bool,
    /// A Stop was held for work: `S==running && closed`.
    pub held: bool,
    /// `@agent_bg_owner`: `user|agent|""`.
    pub owner: String,
}

/// `kids`: counts over `D(w)` (section 2.3; filled by verdict.rs via
/// family.rs, then [`apply_kids`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Kids {
    /// `|D(w)|`.
    pub total: u32,
    /// `D(w)` with `v.busy` `run` or `starting`.
    pub running: u32,
    /// `D(w)` with `v.busy` `ask`.
    pub asking: u32,
    /// `D(w)` with `v.busy` `paused`.
    pub paused: u32,
    /// The descendant with show failed or needs-you that ranks first.
    pub ask: Option<KidAsk>,
}

/// `kids.ask`: `{window_id, state: failed|needs-input}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KidAsk {
    pub window_id: String,
    /// `failed` or `needs-input`.
    pub state: String,
}

/// `family` (section 2.3).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Family {
    /// The validated parent link.
    pub parent: Option<String>,
    /// The top ancestor (itself if none).
    pub root: String,
    /// Direct children, by window_index.
    pub children: Vec<String>,
    /// `@agent_spawn_id`.
    pub spawn_id: Option<String>,
}

/// `pause` (section 2.3).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pause {
    /// `@agent_paused`, EXCEPT when `@agent_limit` is set and `@agent_paused`
    /// equals its 3rd word: then null.
    pub flagged_at: Option<i64>,
    /// `@agent_pause_voided != ""`.
    pub voided: bool,
    /// Trusted `paused.json` lists this window_id (and pane_id when given).
    pub in_saved_set: bool,
}

/// `limit`: `{resets_at, kind, since, lifted_at?}` from `@agent_limit`
/// (`"<resets_at> <type> <since>"`) / `@agent_limit_lifted` (agent-ui
/// `Limit::parse`, copied).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Limit {
    /// Epoch seconds as written; 0 when written 0 or unparseable.
    pub resets_at: i64,
    /// `five_hour | seven_day | ... | model | overage | codex` as written.
    pub kind: String,
    /// When it was marked, when readable.
    pub since: Option<i64>,
    /// `@agent_limit_lifted`: Some(0) for a value that is not all digits.
    pub lifted_at: Option<i64>,
}

impl Limit {
    /// agent-ui `Limit::parse`: None unless `@agent_limit` is set (its
    /// presence is what rate-limited means).
    pub fn parse(raw: &str, lifted: &str) -> Option<Limit> {
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        let num = |s: &str| {
            Some(s).filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).and_then(|s| s.parse::<i64>().ok())
        };
        let mut it = raw.split_whitespace();
        let reset = it.next().and_then(num);
        let kind = it.next().unwrap_or("").to_string();
        let since = it.next().and_then(num);
        let lifted_at = Some(lifted.trim()).filter(|s| !s.is_empty()).map(|s| num(s).unwrap_or(0));
        Some(Limit { resets_at: reset.unwrap_or(0), kind, since, lifted_at })
    }
}

/// `detail {kind, text}`: `@agent_detail_kind`, `@agent_detail`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Detail {
    pub kind: String,
    pub text: String,
}

/// Epoch seconds -> ms for comparing with `H.status_at_ms`, saturating: the
/// seconds come from tmux options any writer can mangle (a 17-digit value
/// must not panic a debug build or wrap in release).
fn ms(secs: i64) -> i64 {
    secs.saturating_mul(1000)
}

/// One window's own record (section 2.3), everything its own inputs decide:
/// identity, `turn`, `ask`, `work` (with `own`/`out` as if no kids: call
/// [`apply_kids`] after), `pause`, `limit`, bookkeeping, `approx` for A1-A3
/// (A4 for `alive` null). `kids`, `family` default; `v` default (verdict.rs
/// fills it). `h` is the window's H (`harness::pick`, claude or codex); `now` in
/// epoch seconds. `tracked` = `row.has_record()`.
///
/// `H` is used only for its own kind (a Claude session file for `claude`, a
/// codex record for `codex`, section 2.2); any other `h` is ignored. `alive` is `H.alive` when H has a pid, else null (+A4).
pub fn build(row: &WindowRow, h: Option<&HarnessRec>, files: &PauseFiles, now: i64) -> Record {
    let marker = row.asleep();
    // A sleeping tab whose every other option was lost keeps the marker's
    // kind (abby is Claude Code: kind claude, harness abby); with
    // `@agent_kind` set, kind and harness are the window options', as always.
    let (kind, marker_harness) = match (row.kind.trim(), marker.as_ref().map(|m| m.kind.as_str())) {
        ("", Some("abby")) => ("claude".to_string(), Some("abby")),
        ("", Some(k)) => (k.to_string(), None),
        (k, _) => (k.to_string(), None),
    };
    let claude = kind == "claude";
    // H is the kind's own record: a Claude session file for claude, a
    // codex record (status from its rollout: busy while the last turn
    // marker is a task_started, waiting on an open question) for codex.
    let h = h.filter(|h| if h.is_codex() { kind == crate::harness::CODEX } else { claude });
    let tracked = row.has_record();
    let s = row.state.trim();
    let closed = row.closed();
    let te = row.te();
    let to = row.to();
    let since = row.since_epoch();
    let pend = row.pend(now);
    let hs = h.map_or("", |h| h.status.as_str());
    let hat = h.and_then(|h| h.status_at_ms);
    let gear = set(&row.workflow);
    let ask_bg = set(&row.ask_bg);
    let mut approx: Vec<String> = Vec::new();

    // CLAUDE'S OWN STATUS, AHEAD OF ITS HOOKS (2026-12-22). Its session file
    // flips within ~10 ms; the hook that writes the raw state comes 0.3-1.5 s
    // later, or (a long approved tool: PostToolUse is its first; Esc: none)
    // much later. A flip a full second after the raw state was written is
    // newer than it (`since` has whole seconds).
    let flipped = !h.is_some_and(|h| h.is_codex()) && matches!((hat, since), (Some(a), Some(s)) if a >= ms(s.saturating_add(1)));
    // [A5] a gate answered: its dialog is gone and Claude works on.
    let answered = s == "needs-input" && !ask_bg && hs == "busy" && flipped;
    // [A6] a turn stopped with no Stop (Esc): Claude sits at its prompt
    // (`shell`: maybe with a background shell out; see `esc_unchecked` in
    // verdict.rs). Any
    // Stop since the raw `running` (whoever's turn it named) held it there on
    // purpose, for work still out: not this.
    let held = matches!((&te, since), (Some(t), Some(s)) if t.epoch > s);
    let stopped = s == "running" && !closed && !held && matches!(hs, "idle" | "shell") && flipped;
    // --- turn.open (section 2.3) -----------------------------------------
    // Claude's status changed at or after the pending stamp.
    let status_since_pend = matches!((hat, pend), (Some(a), Some(p)) if a >= ms(p));
    // [A2] an approved gate's tool running.
    let approved = s == "idle" && pend.is_some() && hs == "busy" && status_since_pend;
    // A denial: Claude went idle after the stamp.
    let denied = hs == "idle" && status_since_pend;
    // [A2] the idle+pending form of `ask`: a seen gate, still inside its turn.
    let seen_gate = s == "idle" && pend.is_some() && !approved && !denied;
    // Claude busy, and not a busy stamped before a Stop that is under 3 s
    // old (no TE: nothing to race against). A1's timing term; work.own's
    // Claude term uses it too (8.1 case 7). Codex's busy is its rollout's
    // open turn: a Stop blocked by another Stop hook writes no task_complete,
    // so 3 s after that Stop it still reads busy (A1: the turn goes on).
    // NOT A COMPACTION (codex 0.177, the watcher's cx_cont): /compact runs
    // as a turn of its own (task_started with a new turn_id and no
    // `turn_attribution`, then compacted, task_complete). A blocked Stop's
    // turn is the very turn TE names; an open codex turn counts only when it
    // is that turn or an attributed one. Either id unknown: as before.
    let codex_housekeeping = h.is_some_and(|h| {
        h.is_codex()
            && !h.turn_id.is_empty()
            && h.turn_attributed == Some(false)
            && te.as_ref().is_some_and(|te| !te.id.is_empty() && te.id != "-" && te.id != h.turn_id)
    });
    let h_busy_fresh = h.is_some()
        && hs == "busy"
        && !codex_housekeeping
        && te.as_ref().is_none_or(|te| hat.is_some_and(|a| a > ms(te.epoch)) || now.saturating_sub(te.epoch) >= 3);
    // [A1] a blocked Stop continuing.
    let blocked_stop = s == "done" && h_busy_fresh && !gear;
    // A RAISED ASK (needs-input + @agent_ask_bg) stands through a turn Mack
    // did not type (a wake-up, hand-back or peer message: IND's running arm
    // keeps needs-input and rewrites TO with the new turn's id). TE.id !=
    // TO.id alone does NOT mean a turn runs over it: the split-case raise
    // (TO "user t1", TE "<e> t2 loud|quiet") and an Esc'd Claude wake-up
    // (TO t2, TE t1, no Stop) both leave the ids apart with nothing running.
    // So the harness must say so too: Claude's session status busy (A1's
    // fresh-busy input). Without that signal (other harnesses, no session
    // file) the turn reads closed; their gear still counts as `work.own`
    // (under-reporting is the safe side: the pause key skips the tab).
    let raised_ask_turn = s == "needs-input" && ask_bg && te.is_some() && !closed && h_busy_fresh;
    // STOP SETTLE (see STOP_SETTLE): the Stop that just closed the turn said
    // the agent is not finished. QUEUED: a prompt was waiting in Claude's
    // queue, so the next turn starts at once (not over a pause, a limit or
    // a failure, which decide the window themselves). HELD: it held
    // `running` for background work the gear does not show yet. QUEUED does
    // not ask for `closed`: in Claude's split case the queued prompt's own
    // UserPromptSubmit ran when Mack queued it, so TO already names the next
    // turn (TE.id != TO.id) while the Stop wrote `done` under it.
    let te_fresh = te.as_ref().is_some_and(|t| crate::input::fresh(now, t.epoch, STOP_SETTLE));
    let te_verdict = te.as_ref().map_or("", |t| t.verdict.as_str());
    let queued_next = te_fresh
        && matches!(s, "running" | "done" | "idle")
        && !matches!(te_verdict, "paused" | "limited" | "failed")
        && te.as_ref().is_some_and(|t| row.turn_next_names(t));
    // Not a Stop held FOR children (`@agent_kids_hold`): that hold is their
    // work, not its own, and show rule 5 decides it (paused/working by kids).
    let held_settle = te_fresh && closed && !queued_next && s == "running" && set(&row.bg_owner) && !set(&row.kids_hold) && !gear;
    let settle = if queued_next {
        Settle::Queued
    } else if held_settle {
        Settle::Held
    } else {
        Settle::None
    };
    let open = (s == "running" && !closed && !stopped)
        || (s == "needs-input" && !ask_bg)
        || raised_ask_turn
        || blocked_stop
        || approved
        || seen_gate
        || queued_next;
    if blocked_stop {
        approx.push(A1.into());
    }
    if approved || seen_gate {
        approx.push(A2.into());
    }
    if answered {
        approx.push(A5.into());
    }
    if stopped {
        approx.push(A6.into());
    }

    // --- turn.state / turn.seen --------------------------------------------
    let verdict = te.as_ref().map_or("", |t| t.verdict.as_str());
    let (state, seen) = if open {
        (TurnState::Running, false)
    } else {
        match s {
            "running" if stopped => (TurnState::Idle, false),
            // closed, held: by TE.verdict.
            "running" => (
                match verdict {
                    "quiet" => TurnState::Idle,
                    "paused" | "limited" => TurnState::Paused,
                    "failed" => TurnState::Failed,
                    _ => TurnState::Done,
                },
                false,
            ),
            "needs-input" | "done" => (TurnState::Done, false),
            "idle" if row.detail_kind.trim() == "done" && closed => (TurnState::Done, true),
            "failed" => (TurnState::Failed, false),
            "paused" => (TurnState::Paused, false),
            _ => (TurnState::Idle, false),
        }
    };
    let turn = Turn {
        open,
        state,
        seen,
        id: to.as_ref().map(|t| t.id.clone()).filter(|i| real_id(i)),
        start: row.ts(),
        end: te.as_ref().filter(|_| closed).map(|t| t.epoch),
        result: te.as_ref().filter(|_| closed).map(|t| t.verdict.clone()).filter(|v| !v.is_empty()),
        origin: match to.as_ref().map(|t| t.who.as_str()) {
            Some("user") => Origin::Mack,
            Some("agent") => Origin::Agent,
            _ => Origin::Unknown,
        },
    };

    // --- ask -------------------------------------------------------------
    // [A3] a dialog is up over a raw `running`: its hook never landed, or
    // (`lost_gate`: Claude has waited since BEFORE that `running`) it did and
    // something else's hook wrote `running` over it, such as a subagent's
    // heartbeat over a gate Mack had looked at. `waiting` ends within ~10 ms
    // of an answer, so one that outlives the `running` by 2 s was not
    // answered, whichever came first.
    let waiting_over = s == "running" && hs == "waiting";
    let lost_gate = waiting_over
        && h.is_some_and(|h| h.alive)
        && matches!((hat, since), (Some(a), Some(s)) if a < ms(s) && now.saturating_sub(s) >= 2);
    let missed_hook = lost_gate
        || (waiting_over && hat.is_some_and(|a| a >= ms(since.unwrap_or(0)) && now.saturating_sub(a / 1000) >= 2));
    if missed_hook {
        approx.push(A3.into());
    }
    let ask = ((s == "needs-input" && !answered) || seen_gate || missed_hook).then(|| Ask {
        kind: match row.detail_kind.trim() {
            // `startup`: agent-spawn's NOT STARTED ask (a child held before
            // its first turn by a startup dialog): a plain ask that quotes
            // the screen, never a permission prompt (no allow/deny).
            "ask" | "startup" => AskKind::Ask,
            "note" => AskKind::Note,
            _ => AskKind::Perm,
        },
        from: row.ask_from.clone(),
        raised: if ask_bg {
            AskRaised::NeedsYou
        } else if missed_hook {
            AskRaised::Harness
        } else {
            AskRaised::Gate
        },
        // A lost gate's own detail is still on the window (no heartbeat
        // writes one).
        detail: if missed_hook && !(lost_gate && matches!(row.detail_kind.trim(), "perm" | "ask")) {
            "waiting (no hook)".into()
        } else {
            row.detail.clone()
        },
        // (A lost gate: seen if he looked since the dialog came up; the raw
        // stamp is the `running` written over it.)
        seen: seen_gate
            || matches!((row.seen_at_epoch(), if lost_gate { hat.map(|a| a / 1000) } else { since }), (Some(a), Some(s)) if a >= s),
        since,
    });

    // --- work (own/out as if no kids; apply_kids finishes them) ------------
    let cua = set(&row.cua);
    let own = (!open && h_busy_fresh) || gear || held_settle;
    let work = Work {
        gear,
        own,
        cua_live: cua && open,
        cua_tail: cua,
        out: own,
        held: s == "running" && closed,
        owner: row.bg_owner.trim().to_string(),
    };

    // --- identity --------------------------------------------------------
    let pane = h
        .and_then(|h| row.panes.iter().find(|p| p.id == h.pane_id))
        .or_else(|| row.panes.iter().find(|p| p.active && !p.dash))
        .or_else(|| row.panes.iter().find(|p| !p.dash));
    let pane_id = pane.map(|p| p.id.clone());
    // A CODEX record that does not prove its frontend live (pid gone, or a
    // reused pid: `harness::frontend_live`) is NOT proof the agent is gone:
    // records outlive a killed codex (no SessionEnd), and a live codex whose
    // own record is not written yet (right after a wake, before its
    // SessionStart) may sit beside a stale one. Unknown, never false: so
    // `safe_to_close` never says "agent process gone" on its word, and
    // sleep falls back to the pane's foreground command (`foreign_fg`).
    let alive = h.and_then(|h| h.pid.map(|_| h.alive)).filter(|a| *a || !h.is_some_and(|h| h.is_codex()));
    let asleep = marker.map(|m| Asleep { since: m.since, kind: m.kind, sid: m.sid });
    if alive.is_none() && tracked {
        approx.push(A4.into());
    }
    // AGENT SLEEP, "does a live harness answer for the window?" per kind:
    // - claude (abby too: Claude Code, its session files under
    //   ~/.claude-abby/sessions): H, the session file joined to the window,
    //   its pid alive (`alive`). A sleeping Claude has none alive.
    // - codex: its record's live pid (`alive`) when it has one, else as
    //   the kinds below.
    // - every other kind (opencode, grok, copilot, agy) has no
    //   session file here (`alive` is always null): a pane whose foreground
    //   command is neither a shell nor the sleep viewer (`pane_cmds`,
    //   [`WindowRow::foreign_fg`]). Asleep, the pane runs the viewer; woken,
    //   the resume command runs the harness (as `node`, `codex`, ...).
    // Only asked of a marked window.
    // (Only the agent's pane: a split beside it never wakes the tab.)
    let fg = if asleep.is_some() && !claude { row.foreign_fg(pane_id.as_deref(), crate::input::viewer_comms()) } else { None };
    // A SLEEPING tab (`verdict::asleep_dormant`: the marker set, no live
    // harness): its agent process is gone, so nothing of its old turn, ask
    // or work can still be running, whatever the options left behind say.
    // Its turn reads closed and idle, no ask, no work, so every reader of
    // these fields sees the idle agent it was put to sleep as.
    let dormant = asleep.is_some() && alive != Some(true) && fg.is_none();
    let (turn, ask, work, h_busy_fresh, settle) = if dormant {
        (Turn { open: false, state: TurnState::Idle, seen: false, ..turn }, None, Work::default(), false, Settle::None)
    } else {
        (turn, ask, work, h_busy_fresh, settle)
    };

    // --- pause -----------------------------------------------------------
    // limit_mark writes @agent_paused and @agent_limit's 3rd word from one
    // epoch: that flag is the limit's, not the pause key's.
    let limit_owned = set(&row.limit) && row.limit.split_whitespace().nth(2) == Some(row.paused.trim());
    let pause = Pause {
        flagged_at: digits(&row.paused).filter(|_| !limit_owned),
        voided: set(&row.pause_voided),
        in_saved_set: files.in_saved_set(row.start_time, &row.window_id, pane_id.as_deref()),
    };

    Record {
        window_id: row.window_id.clone(),
        session: row.session.clone(),
        window_index: row.window_index,
        linked: row.linked,
        hidden: row.hidden(),
        home: row.home(),
        pane_pid: pane.and_then(|p| p.pid),
        pane_id,
        pid: h.and_then(|h| h.pid),
        // Asleep, the marker's sid first: it is the session the wake
        // resumes, for every kind (closed-tabs.sh tied it to the process
        // before the kill); awake, a leftover marker's sid comes last.
        agent_session_id: asleep
            .as_ref()
            .filter(|_| dormant)
            .map(|a| a.sid.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| Some(row.session_id.trim().to_string()).filter(|s| !s.is_empty()))
            .or_else(|| h.map(|h| h.session_id.clone()).filter(|s| !s.is_empty()))
            .or_else(|| asleep.as_ref().map(|a| a.sid.clone()).filter(|s| !s.is_empty())),
        harness: Some(row.harness.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| marker_harness.map(str::to_string))
            .unwrap_or_else(|| kind.clone()),
        kind,
        label: if set(&row.summary) { row.summary.clone() } else { row.window_name.clone() },
        alive,
        harness_record: h.map(|h| HarnessInfo {
            status: h.status.clone(),
            status_at_ms: h.status_at_ms,
            source: if h.is_codex() { crate::harness::CODEX_SOURCE.into() } else { "claude-session".into() },
        }),
        legacy_state: row.state.clone(),
        turn,
        ask,
        work,
        kids: Kids::default(),
        family: Family {
            parent: None,
            root: row.window_id.clone(),
            children: Vec::new(),
            spawn_id: Some(row.spawn_id.trim().to_string()).filter(|s| !s.is_empty()),
        },
        pause,
        limit: Limit::parse(&row.limit, &row.limit_lifted),
        since,
        detail: Detail { kind: row.detail_kind.clone(), text: row.detail.clone() },
        progress: row.progress.clone(),
        progress_eta: row.progress_eta.clone(),
        key: row.key.clone(),
        slot: row.slot.clone(),
        seen_at: row.seen_at_epoch(),
        asleep,
        fg,
        approx,
        v: Verdicts::default(),
        tracked,
        h_busy_fresh,
        owed: set(&row.ask_open),
        settle,
    }
}

/// An option counts as set: non-empty after trimming.
fn set(s: &str) -> bool {
    !s.trim().is_empty()
}

/// Set `rec.kids` and finish the kid-dependent `work` terms: `work.own` =
/// `(kind==claude && !turn.open && H.status==busy)` or `(gear &&
/// kids.running+kids.asking+kids.paused == 0)`; `work.out` = `own ||
/// kids.running > 0 || kids.asking > 0`. [A4] is pushed (once) whenever the
/// gear decides `own` without Claude's own status: either way (own via the
/// gear alone, or busy kids taken to explain the gear) it is the
/// approximation.
///
/// A SLEEPING record ([`crate::verdict::asleep_dormant`]) keeps `work.own`
/// and `work.out` false whatever its kids do: `work.out` is what spins its
/// row and lights its gear (agent-ui `in_flight`, `v.glyph`), and a sleeping
/// agent has nothing out of its own. Its children's work stays truthful
/// where it belongs: `kids.*` here and `v.family_busy` (agent-sleep.sh
/// refuses to sleep a parent with a busy child; this is for one that is
/// asleep anyway, a child spawned or woken under it later).
pub fn apply_kids(rec: &mut Record, kids: Kids) {
    if crate::verdict::asleep_dormant(rec) {
        rec.work.own = false;
        rec.work.out = false;
        rec.kids = kids;
        return;
    }
    // (h_busy_fresh is false without the kind's own H: claude or codex.)
    let claude_own = !rec.turn.open && rec.h_busy_fresh;
    let gear_own = rec.work.gear && kids.running + kids.asking + kids.paused == 0;
    rec.work.own = claude_own || gear_own || rec.settle == Settle::Held;
    rec.work.out = rec.work.own || kids.running > 0 || kids.asking > 0;
    if rec.work.gear && !claude_own && !rec.approx.iter().any(|a| a == A4) {
        rec.approx.push(A4.into());
    }
    rec.kids = kids;
}

impl Record {
    /// Every field but `v`, in section 2.3 order.
    fn fields_json(&self) -> Vec<(String, Value)> {
        let obj = |v: Value| match v {
            Value::Obj(kv) => kv,
            _ => unreachable!(),
        };
        let t = &self.turn;
        let w = &self.work;
        let k = &self.kids;
        let f = &self.family;
        let p = &self.pause;
        obj(crate::obj![
            ("window_id", &self.window_id),
            ("session", &self.session),
            ("window_index", self.window_index),
            ("linked", self.linked),
            ("hidden", self.hidden),
            ("home", self.home),
            ("pane_id", self.pane_id.clone()),
            ("pane_pid", self.pane_pid),
            ("pid", self.pid),
            ("agent_session_id", self.agent_session_id.clone()),
            ("kind", &self.kind),
            ("harness", &self.harness),
            ("label", &self.label),
            ("alive", self.alive),
            (
                "harness_record",
                self.harness_record.as_ref().map(|h| crate::obj![
                    ("status", &h.status),
                    ("status_at_ms", h.status_at_ms),
                    ("source", &h.source),
                ])
            ),
            ("legacy_state", &self.legacy_state),
            (
                "turn",
                crate::obj![
                    ("open", t.open),
                    ("state", t.state.as_str()),
                    ("seen", t.seen),
                    ("id", t.id.clone()),
                    ("start", t.start),
                    ("end", t.end),
                    ("result", t.result.clone()),
                    ("origin", t.origin.as_str()),
                ]
            ),
            (
                "ask",
                self.ask.as_ref().map(|a| crate::obj![
                    ("kind", a.kind.as_str()),
                    ("from", &a.from),
                    ("raised", a.raised.as_str()),
                    ("detail", &a.detail),
                    ("seen", a.seen),
                    ("since", a.since),
                ])
            ),
            (
                "work",
                crate::obj![
                    ("gear", w.gear),
                    ("own", w.own),
                    ("cua_live", w.cua_live),
                    ("cua_tail", w.cua_tail),
                    ("out", w.out),
                    ("held", w.held),
                    ("owner", &w.owner),
                ]
            ),
            (
                "kids",
                crate::obj![
                    ("total", k.total),
                    ("running", k.running),
                    ("asking", k.asking),
                    ("paused", k.paused),
                    ("ask", k.ask.as_ref().map(|a| crate::obj![("window_id", &a.window_id), ("state", &a.state)])),
                ]
            ),
            (
                "family",
                crate::obj![
                    ("parent", f.parent.clone()),
                    ("root", &f.root),
                    ("children", f.children.clone()),
                    ("spawn_id", f.spawn_id.clone()),
                ]
            ),
            ("pause", crate::obj![("flagged_at", p.flagged_at), ("voided", p.voided), ("in_saved_set", p.in_saved_set)]),
            (
                "limit",
                self.limit.as_ref().map(|l| crate::obj![
                    ("resets_at", l.resets_at),
                    ("kind", &l.kind),
                    ("since", l.since),
                    ("lifted_at", l.lifted_at),
                ])
            ),
            ("since", self.since),
            ("detail", crate::obj![("kind", &self.detail.kind), ("text", &self.detail.text)]),
            ("progress", &self.progress),
            ("progress_eta", &self.progress_eta),
            ("key", &self.key),
            ("slot", &self.slot),
            ("seen_at", self.seen_at),
            ("asleep", self.asleep.as_ref().map(|a| crate::obj![("since", a.since), ("kind", &a.kind), ("sid", &a.sid)])),
            ("approx", self.approx.clone()),
        ])
    }

    /// Section 6 Record JSON: section 2.3 field names, nested as dotted
    /// (`turn: {...}`), plus `"v": self.v.to_json()`. `tracked` is not
    /// written. Enums as their `as_str`. Nullable objects (`ask`, `limit`,
    /// `harness_record`, `kids.ask`) are JSON null when absent.
    pub fn to_json(&self) -> Value {
        let mut kv = self.fields_json();
        kv.push(("v".into(), self.v.to_json()));
        Value::Obj(kv)
    }

    /// `get --field NAME` (section 4) for a dotted Record path (`turn.open`,
    /// `kids.paused`, `ask.kind`, `v.show.why`, ...): walks [`to_json`]
    /// (Self::to_json). None for an unknown path. (Verdict names and
    /// `NAME.why` are resolved by main via `Verdicts::by_name` first.)
    /// A known path under a null object (`ask.kind` with no ask) is
    /// `Some(Null)`, not unknown; an array takes a numeric index
    /// (`family.children.0`; out of range: null).
    pub fn field(&self, path: &str) -> Option<Value> {
        if path.is_empty() {
            return None;
        }
        let parts: Vec<&str> = path.split('.').collect();
        let root = if parts[0] == "v" { self.to_json() } else { Value::Obj(self.fields_json()) };
        match walk(&root, &parts) {
            Walk::Found(v) => Some(v.clone()),
            Walk::Unknown => None,
            // Under a null: known iff the path exists when every nullable
            // object is present.
            Walk::NullAt => walk(&Value::Obj(Record::schema().fields_json()), &parts).found().then_some(Value::Null),
        }
    }

    /// A record with every nullable object present: the set of valid paths.
    fn schema() -> Record {
        let mut r = Record {
            ask: Some(Ask::default()),
            limit: Some(Limit::default()),
            harness_record: Some(HarnessInfo::default()),
            asleep: Some(Asleep::default()),
            ..Record::default()
        };
        r.kids.ask = Some(KidAsk::default());
        r
    }
}

enum Walk<'a> {
    Found(&'a Value),
    /// A null was reached with path parts left.
    NullAt,
    Unknown,
}

impl Walk<'_> {
    fn found(&self) -> bool {
        matches!(self, Walk::Found(_))
    }
}

static NULL: Value = Value::Null;

fn walk<'a>(root: &'a Value, parts: &[&str]) -> Walk<'a> {
    let mut cur = root;
    for part in parts {
        cur = match cur {
            Value::Obj(_) => match cur.get(part) {
                Some(v) => v,
                None => return Walk::Unknown,
            },
            Value::Arr(a) => match part.parse::<usize>() {
                Ok(i) => a.get(i).unwrap_or(&NULL),
                Err(_) => return Walk::Unknown,
            },
            Value::Null => return Walk::NullAt,
            _ => return Walk::Unknown,
        };
    }
    Walk::Found(cur)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{PausedFile, PausedTarget};

    const NOW: i64 = 1000;

    /// A claude H joined to pane %5, pid 42, alive.
    fn h(status: &str, at_ms: i64) -> HarnessRec {
        HarnessRec {
            pid: Some(42),
            session_id: "sess-h".into(),
            window_id: "@1".into(),
            pane_id: "%5".into(),
            status: status.into(),
            status_at_ms: Some(at_ms),
            updated_at_ms: Some(at_ms),
            alive: true,
            ..HarnessRec::default()
        }
    }

    fn base(pairs: &[(&str, &str)]) -> WindowRow {
        let mut r = WindowRow::from_pairs(&[("window_id", "@1"), ("session_name", "main"), ("window_index", "3"), ("panes", "p0%4:40 A1%5:50")]);
        for (k, v) in pairs {
            assert!(r.set(k, v));
        }
        r
    }

    fn b(pairs: &[(&str, &str)], h: Option<HarnessRec>) -> Record {
        b_at(pairs, h, NOW)
    }

    fn b_at(pairs: &[(&str, &str)], h: Option<HarnessRec>, now: i64) -> Record {
        let mut r = build(&base(pairs), h.as_ref(), &PauseFiles::default(), now);
        apply_kids(&mut r, Kids::default());
        r
    }

    fn claude<'a>(pairs: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        let mut v = vec![("@agent_kind", "claude")];
        v.extend_from_slice(pairs);
        v
    }

    #[test]
    fn identity() {
        let r = b(&[("@agent_state", "running"), ("@agent_kind", "codex"), ("window_name", "zsh"), ("@space_hidden", "1"), ("@space_home", "1")], None);
        assert_eq!((r.window_id.as_str(), r.session.as_str(), r.window_index, r.linked), ("@1", "main", 3, 1));
        assert!(r.hidden && r.home && r.tracked);
        assert_eq!((r.pane_id.as_deref(), r.pane_pid), (Some("%5"), Some(50)), "active non-dashboard pane");
        assert_eq!((r.pid, r.alive, r.harness_record.as_ref()), (None, None, None));
        assert_eq!((r.kind.as_str(), r.harness.as_str(), r.label.as_str()), ("codex", "codex", "zsh"));
        assert_eq!(r.legacy_state, "running");
        assert_eq!(r.approx, vec![A4], "alive null");
        assert_eq!(r.agent_session_id, None);

        // H's pane wins when it is in the window; pid, session id, alive, harness_record from H.
        let mut hh = h("idle", 5);
        hh.pane_id = "%4".into();
        let r = b(&claude(&[("@agent_state", "idle"), ("@agent_harness", "abby"), ("@agent_summary", "fix x")]), Some(hh.clone()));
        assert_eq!((r.pane_id.as_deref(), r.pane_pid, r.pid, r.alive), (Some("%4"), Some(40), Some(42), Some(true)));
        assert_eq!(r.agent_session_id.as_deref(), Some("sess-h"));
        assert_eq!((r.harness.as_str(), r.label.as_str()), ("abby", "fix x"));
        assert_eq!(r.harness_record, Some(HarnessInfo { status: "idle".into(), status_at_ms: Some(5), source: "claude-session".into() }));
        assert!(r.approx.is_empty());
        let r = b(&claude(&[("@agent_session_id", "sess-opt")]), Some(hh.clone()));
        assert_eq!(r.agent_session_id.as_deref(), Some("sess-opt"));
        // A dead pid: alive false; no pid: null.
        hh.alive = false;
        assert_eq!(b(&claude(&[]), Some(hh.clone())).alive, Some(false));
        hh.pid = None;
        assert_eq!(b(&claude(&[]), Some(hh.clone())).alive, None);
        // H is claude-only.
        let r = b(&[("@agent_kind", "codex")], Some(h("busy", 5)));
        assert_eq!((r.pid, r.harness_record.as_ref()), (None, None));
        // A CODEX record whose frontend is not proven live is unknown, never
        // "gone" (records outlive a killed codex; a reused pid): alive null,
        // so safe_to_close never reads "agent process gone" from it.
        let mut cx = HarnessRec { tool: crate::harness::CODEX.into(), ..h("", 5) };
        cx.pane_id = "%4".into();
        cx.alive = false;
        let cw = [("@agent_kind", "codex"), ("@agent_state", "running")];
        assert_eq!(b(&cw, Some(cx.clone())).alive, None, "dead codex record: unknown");
        cx.alive = true;
        assert_eq!(b(&cw, Some(cx.clone())).alive, Some(true), "a proven-live one counts");
        // H's pane not in the window: the active pane; active is a dashboard: first non-dashboard.
        let mut hh = h("idle", 5);
        hh.pane_id = "%9".into();
        assert_eq!(b(&claude(&[]), Some(hh)).pane_id.as_deref(), Some("%5"));
        assert_eq!(b(&[("panes", "D0%4:40 p1%5:50")], None).pane_id.as_deref(), Some("%5"));
        assert_eq!(b(&[("panes", "")], None).pane_id, None);
        // A plain shell: untracked, no A4.
        let r = b(&[], None);
        assert!(!r.tracked && r.approx.is_empty());
    }

    #[test]
    fn turn_open_and_state() {
        let st = |p: &[(&str, &str)], h: Option<HarnessRec>| {
            let r = b(p, h);
            (r.turn.open, r.turn.state, r.turn.seen)
        };
        use TurnState::*;
        let ids = [("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1 -")];
        let with = |extra: &[(&'static str, &'static str)]| {
            let mut v: Vec<(&str, &str)> = ids.to_vec();
            v.extend_from_slice(extra);
            v
        };
        // running, open.
        assert_eq!(st(&with(&[("@agent_state", "running")]), None), (true, Running, false));
        // running, closed (held): by TE.verdict.
        for (v, want) in [("loud", Done), ("quiet", Idle), ("paused", Paused), ("failed", Failed), ("limited", Paused)] {
            let te = format!("300 t1 {v}");
            let p = with(&[("@agent_state", "running")]);
            let mut r = base(&p);
            r.set("@agent_turn_end", &te);
            let rec = build(&r, None, &PauseFiles::default(), NOW);
            assert_eq!((rec.turn.open, rec.turn.state), (false, want), "{v}");
            assert!(rec.work.held);
        }
        // Case 25: a wake-up turn (ids differ) is open.
        assert_eq!(st(&[("@agent_state", "running"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "agent t2 -"), ("@agent_turn_end", "150 t1 quiet")], None).0, true);
        // Case 32: no ids, closed by epoch.
        assert_eq!(st(&[("@agent_state", "running"), ("@agent_turn_start", "100"), ("@agent_turn_end", "300 - loud")], None), (false, Done, false));
        // needs-input: open unless ask_bg; ask_bg -> done.
        assert_eq!(st(&[("@agent_state", "needs-input")], None), (true, Running, false));
        assert_eq!(st(&[("@agent_state", "needs-input"), ("@agent_ask_bg", "1")], None), (false, Done, false));
        // A raised ask: closed by the Stop that raised it. Ids apart is open
        // only when Claude's own status says busy (a wake-up turn running
        // over it); the split-case raise, an Esc'd wake-up, and a harness
        // with no status signal read closed.
        let raised = claude(&[("@agent_state", "needs-input"), ("@agent_ask_bg", "1"), ("@agent_turn_start", "100")]);
        let mk = |to: &'static str, te: &'static str| {
            let mut v = raised.clone();
            v.extend([("@agent_turn_origin", to), ("@agent_turn_end", te)]);
            v
        };
        let busy = || Some(h("busy", 400_000));
        let idle = || Some(h("idle", 400_000));
        assert_eq!(st(&mk("user t1 -", "300 t1 loud"), busy()), (false, Done, false), "raised ask, its turn ended");
        assert_eq!(st(&mk("agent t2 -", "300 t1 loud"), busy()), (true, Running, false), "a wake-up turn over a raised ask, Claude busy");
        assert_eq!(st(&mk("agent t2 -", "300 t1 loud"), idle()), (false, Done, false), "(b) Esc'd wake-up: Claude idle");
        assert_eq!(st(&mk("agent t2 -", "300 t1 loud"), None), (false, Done, false), "(b) no session file");
        assert_eq!(st(&mk("user t1 -", "300 t2 loud"), idle()), (false, Done, false), "(a) split-case raise");
        assert_eq!(st(&mk("user t1 -", "300 t2 quiet"), None), (false, Done, false), "(a) split-case quiet");
        let mut codex = mk("agent t2 -", "300 t1 loud");
        codex[0] = ("@agent_kind", "codex");
        assert_eq!(st(&codex, busy()), (false, Done, false), "no harness signal: closed");
        assert_eq!(st(&[("@agent_state", "done")], None), (false, Done, false));
        // Case 26: idle + detail_kind done + closed -> done, seen.
        assert_eq!(st(&with(&[("@agent_state", "idle"), ("@agent_detail_kind", "done"), ("@agent_turn_end", "300 t1 loud")]), None), (false, Done, true));
        assert_eq!(st(&[("@agent_state", "idle"), ("@agent_detail_kind", "done")], None), (false, Idle, false), "not closed");
        assert_eq!(st(&[("@agent_state", "failed")], None), (false, Failed, false));
        assert_eq!(st(&[("@agent_state", "paused")], None), (false, Paused, false));
        assert_eq!(st(&[], None), (false, Idle, false));
        assert_eq!(st(&[("@agent_state", "weird")], None), (false, Idle, false));
    }

    #[test]
    fn claudes_own_status_leads_its_hooks() {
        let p = |st: &'static str| claude(&[("@agent_state", st), ("@agent_since", "300 x"), ("@agent_detail_kind", "perm"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1 -")]);
        // A gate, then Claude busy again: answered, whatever its tool takes.
        let r = b(&p("needs-input"), Some(h("busy", 301_000)));
        assert!(r.ask.is_none() && r.turn.open && r.approx.contains(&A5.to_string()));
        // Still up; or a busy from the gate's own second or before it.
        for (st, at) in [("waiting", 301_000), ("busy", 300_900), ("busy", 200_000)] {
            assert!(b(&p("needs-input"), Some(h(st, at))).ask.is_some(), "{st} {at}");
        }
        // A raised ask is not a dialog: busy answers nothing.
        let mut raised = p("needs-input");
        raised.push(("@agent_ask_bg", "1"));
        assert!(b(&raised, Some(h("busy", 301_000))).ask.is_some());
        // Esc: Claude at its prompt under `running`.
        for st in ["idle", "shell"] {
            let r = b(&p("running"), Some(h(st, 301_000)));
            assert_eq!((r.turn.open, r.turn.state, r.work.out), (false, TurnState::Idle, false), "{st}");
        }
        // The idle from BEFORE this turn (its hook just wrote `running`).
        assert!(b(&p("running"), Some(h("idle", 299_000))).turn.open);
        assert!(b(&p("running"), Some(h("busy", 301_000))).turn.open);
        // A Stop (of a turn the origin does not name: a queued prompt's) held
        // it `running` for work still out: not an Esc.
        let mut held = p("running");
        held.push(("@agent_turn_end", "310 t2 loud"));
        assert!(b(&held, Some(h("shell", 311_000))).turn.open);
        held.last_mut().unwrap().1 = "299 t0 loud"; // the turn before it
        assert!(!b(&held, Some(h("shell", 311_000))).turn.open);
    }

    #[test]
    fn a1_blocked_stop() {
        let p = claude(&[("@agent_state", "done"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1 -"), ("@agent_turn_end", "300 t1 loud")]);
        // Case 6: busy after the Stop.
        let r = b(&p, Some(h("busy", 301_000)));
        assert!(r.turn.open);
        assert_eq!(r.turn.state, TurnState::Running);
        assert_eq!(r.approx, vec![A1]);
        assert_eq!((r.turn.end, r.turn.result.as_deref()), (Some(300), Some("loud")), "TE still recorded");
        // Case 7: the Stop race (busy before the Stop, now - TE < 3).
        let r = b_at(&p, Some(h("busy", 299_000)), 301);
        assert!(!r.turn.open && r.approx.is_empty());
        assert_eq!(r.turn.state, TurnState::Done);
        // ... still busy 3 s after the Stop: continuing.
        assert!(b_at(&p, Some(h("busy", 299_000)), 303).turn.open);
        // Not with the gear, not idle, not codex.
        let mut g = p.clone();
        g.push(("@agent_workflow", "wf"));
        assert!(!b(&g, Some(h("busy", 301_000))).turn.open);
        assert!(!b(&p, Some(h("idle", 301_000))).turn.open);
        let mut c = p.clone();
        c[0] = ("@agent_kind", "codex");
        assert!(!b(&c, Some(h("busy", 301_000))).turn.open);
        // CODEX with its own H (a codex record, status from the rollout):
        // the same A1. A blocked Stop writes no task_complete, so the
        // turn's task_started (before the Stop) still reads busy 3 s on.
        let cx = |status: &str, at: i64| HarnessRec { tool: crate::harness::CODEX.into(), ..h(status, at) };
        let r = b_at(&c, Some(cx("busy", 299_000)), 303);
        assert!(r.turn.open, "codex blocked Stop");
        assert_eq!(r.approx, vec![A1]);
        assert_eq!(r.harness_record.as_ref().map(|x| x.source.as_str()), Some("codex-rollout"));
        assert!(!b_at(&c, Some(cx("busy", 299_000)), 301).turn.open, "codex Stop race");
        assert!(!b(&c, Some(cx("idle", 301_000))).turn.open, "codex task_complete");
        // ...and a codex H never answers for a claude window.
        assert!(!b(&p, Some(cx("busy", 301_000))).turn.open);
        // NOT A COMPACTION (codex 0.177): a /compact after the Stop opens a
        // turn of its own - a new turn_id with no turn_attribution. Not the
        // blocked Stop's turn (TE names t1): no revival. The Stop's own
        // turn still busy, or an attributed new turn, is A1 as before.
        let turn = |id: &str, attributed: Option<bool>| HarnessRec { turn_id: id.into(), turn_attributed: attributed, ..cx("busy", 299_000) };
        assert!(!b_at(&c, Some(turn("t9", Some(false))), 303).turn.open, "codex compaction turn");
        assert!(b_at(&c, Some(turn("t1", Some(false))), 303).turn.open, "codex blocked Stop, same turn");
        assert!(b_at(&c, Some(turn("t9", Some(true))), 303).turn.open, "codex attributed new turn");
        assert!(b_at(&c, Some(turn("", Some(false))), 303).turn.open, "turn id unknown: as before");
        assert!(b_at(&c, Some(turn("t9", None)), 303).turn.open, "a codex that writes no attribution: as before");
    }

    #[test]
    fn mangled_epochs_do_not_overflow() {
        // The reviewer's repro: a 17-digit TE epoch (x1000 overflowed i64 and
        // panicked a debug build at the A1 term). Saturated: Claude's busy
        // cannot be "after" it, and it is not 3 s old: no blocked Stop.
        let huge = "99999999999999999";
        let te = format!("{huge} t1 loud");
        let mut r = base(&claude(&[("@agent_state", "done"), ("@agent_turn_origin", "user t1")]));
        r.set("@agent_turn_end", &te);
        let rec = build(&r, Some(&h("busy", 301_000)), &PauseFiles::default(), NOW);
        assert!(!rec.turn.open && rec.approx.is_empty());
        // i64::MAX everywhere a second count is scaled to ms.
        let max = i64::MAX.to_string();
        for (k, s) in [("@agent_turn_end", "done"), ("@agent_pending", "idle"), ("@agent_since", "running")] {
            let mut r = base(&claude(&[("@agent_state", s)]));
            r.set(k, &max);
            let _ = build(&r, Some(&h("waiting", i64::MAX)), &PauseFiles::default(), NOW);
            let _ = build(&r, Some(&h("busy", i64::MIN)), &PauseFiles::default(), NOW);
        }
        // A pending stamp in ms (far future) is no gate at all.
        let r = b(&claude(&[("@agent_state", "idle"), ("@agent_pending", "1796500853000")]), Some(h("waiting", 975_000)));
        assert!(r.ask.is_none() && !r.turn.open);
    }

    #[test]
    fn a2_pending_gates() {
        let p = claude(&[("@agent_state", "idle"), ("@agent_pending", "970"), ("@agent_since", "960"), ("@agent_detail_kind", "perm"), ("@agent_detail", "Bash: ls")]);
        // Case 13: seen gate (claude waiting).
        let r = b(&p, Some(h("waiting", 975_000)));
        assert!(r.turn.open);
        let a = r.ask.as_ref().unwrap();
        assert!(a.seen);
        assert_eq!((a.kind, a.raised, a.detail.as_str(), a.since), (AskKind::Perm, AskRaised::Gate, "Bash: ls", Some(960)));
        assert_eq!(r.approx, vec![A2]);
        // Case 14: approved, tool running.
        let r = b(&p, Some(h("busy", 980_000)));
        assert!(r.turn.open && r.ask.is_none());
        assert_eq!(r.approx, vec![A2]);
        assert!(!r.work.own, "an open turn is not own work");
        // Busy BEFORE the stamp: not an approval -> still the seen gate.
        assert!(b(&p, Some(h("busy", 960_000))).ask.is_some());
        // Case 15: denied.
        let r = b(&p, Some(h("idle", 980_000)));
        assert!(!r.turn.open && r.ask.is_none() && r.approx.is_empty());
        assert_eq!(r.turn.state, TurnState::Idle);
        // Case 16: a non-claude seen gate / expired stamp.
        let codex = [("@agent_kind", "codex"), ("@agent_state", "idle"), ("@agent_pending", "970")];
        let r = b(&codex, None);
        assert!(r.ask.as_ref().unwrap().seen && r.turn.open);
        let r = b(&[("@agent_kind", "codex"), ("@agent_state", "idle"), ("@agent_pending", "300")], None);
        assert!(r.ask.is_none() && !r.turn.open);
    }

    #[test]
    fn ask_fields() {
        let r = b(&[("@agent_state", "needs-input"), ("@agent_detail_kind", "ask"), ("@agent_ask_from", "main"), ("@agent_since", "900"), ("@agent_detail", "Which?")], None);
        let a = r.ask.unwrap();
        assert_eq!((a.kind, a.from.as_str(), a.raised, a.detail.as_str(), a.seen, a.since), (AskKind::Ask, "main", AskRaised::Gate, "Which?", false, Some(900)));
        let a = b(&[("@agent_state", "needs-input"), ("@agent_detail_kind", "note"), ("@agent_since", "900"), ("@agent_seen_at", "900"), ("@agent_ask_bg", "1")], None).ask.unwrap();
        assert_eq!((a.kind, a.raised, a.seen), (AskKind::Note, AskRaised::NeedsYou, true));
        let a = b(&[("@agent_state", "needs-input"), ("@agent_detail_kind", "tool"), ("@agent_since", "900"), ("@agent_seen_at", "899")], None).ask.unwrap();
        assert_eq!((a.kind, a.seen), (AskKind::Perm, false));
        let a = b(&[("@agent_state", "needs-input"), ("@agent_detail_kind", "startup"), ("@agent_since", "900"),
                    ("@agent_detail", "startup dialog: Is this a project you trust?")], None).ask.unwrap();
        assert_eq!((a.kind, a.raised, a.detail.as_str()), (AskKind::Ask, AskRaised::Gate, "startup dialog: Is this a project you trust?"));
        assert!(b(&[("@agent_state", "running")], None).ask.is_none());
    }

    #[test]
    fn a3_missed_hook() {
        let p = claude(&[("@agent_state", "running"), ("@agent_since", "900")]);
        // Case 33.
        let r = b(&p, Some(h("waiting", 905_000)));
        let a = r.ask.as_ref().unwrap();
        assert_eq!((a.raised, a.detail.as_str(), a.seen), (AskRaised::Harness, "waiting (no hook)", false));
        assert_eq!(r.approx, vec![A3]);
        assert!(r.turn.open);
        // Under 2 s old: no ask yet (its hook may be on its way).
        assert!(b(&p, Some(h("waiting", 999_000))).ask.is_none());
        assert!(b(&p, Some(h("busy", 905_000))).ask.is_none());
    }

    #[test]
    fn a3_lost_gate() {
        // `running` written over a gate still on screen (a subagent's
        // heartbeat, 2026-12-22): Claude has been waiting since before it.
        let p = |seen: &'static str| {
            claude(&[("@agent_state", "running"), ("@agent_since", "900"), ("@agent_detail_kind", "perm"),
                     ("@agent_detail", "Bash git push"), ("@agent_seen_at", seen)])
        };
        let r = b(&p("895"), Some(h("waiting", 890_000)));
        let a = r.ask.as_ref().unwrap();
        assert_eq!((a.kind, a.raised, a.detail.as_str(), a.seen), (AskKind::Perm, AskRaised::Harness, "Bash git push", true));
        assert_eq!(r.approx, vec![A3]);
        assert!(r.turn.open);
        // Last looked at before the dialog came up: not seen.
        assert!(!b(&p("880"), Some(h("waiting", 890_000))).ask.unwrap().seen);
        // The detail is something else's: not quoted as the dialog's.
        let r = b(&claude(&[("@agent_state", "running"), ("@agent_since", "900"), ("@agent_detail_kind", "tool"), ("@agent_detail", "do it")]),
                  Some(h("waiting", 890_000)));
        assert_eq!(r.ask.unwrap().detail, "waiting (no hook)");
        // Answered: Claude is busy again, before or after the hook's write.
        assert!(b(&p("895"), Some(h("busy", 899_900))).ask.is_none());
        assert!(b(&p("895"), Some(h("busy", 901_000))).ask.is_none());
        // `running` under 2 s old: the status may be about to follow it.
        let fresh = claude(&[("@agent_state", "running"), ("@agent_since", "999")]);
        assert!(b(&fresh, Some(h("waiting", 990_000))).ask.is_none());
        // A dead session's file proves no dialog.
        assert!(b(&p("895"), Some(HarnessRec { alive: false, ..h("waiting", 890_000) })).ask.is_none());
    }

    #[test]
    fn turn_ids_and_origin() {
        let r = b(&[("@agent_state", "running"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1 -"), ("@agent_turn_end", "300 t1 loud")], None);
        assert_eq!((r.turn.id.as_deref(), r.turn.start, r.turn.end, r.turn.result.as_deref(), r.turn.origin), (Some("t1"), Some(100), Some(300), Some("loud"), Origin::Mack));
        // Open turn: no end/result even with a stale TE.
        let r = b(&[("@agent_state", "running"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "agent t2 x"), ("@agent_turn_end", "150 t1 quiet")], None);
        assert_eq!((r.turn.id.as_deref(), r.turn.end, r.turn.result.as_deref(), r.turn.origin), (Some("t2"), None, None, Origin::Agent));
        let r = b(&[("@agent_state", "running"), ("@agent_turn_origin", "codex - x")], None);
        assert_eq!((r.turn.id.as_deref(), r.turn.origin), (None, Origin::Unknown));
    }

    #[test]
    fn work_terms() {
        // gear, kids none: own via the gear [A4]; owner; out.
        let r = b(&[("@agent_state", "running"), ("@agent_turn_end", "300 - loud"), ("@agent_workflow", "wf"), ("@agent_bg_owner", "user")], None);
        assert!(r.work.gear && r.work.own && r.work.out && r.work.held && !r.turn.open);
        assert_eq!(r.work.owner, "user");
        assert!(r.approx.contains(&A4.to_string()));
        assert_eq!(r.approx.iter().filter(|a| *a == A4).count(), 1, "A4 once");
        // Busy kids explain the gear: not own, out through the kids.
        let mut r = build(&base(&[("@agent_state", "idle"), ("@agent_workflow", "wf")]), None, &PauseFiles::default(), NOW);
        apply_kids(&mut r, Kids { total: 1, running: 1, ..Kids::default() });
        assert!(!r.work.own && r.work.out);
        assert_eq!(r.kids.running, 1);
        // Paused kids only: not own, not out.
        apply_kids(&mut r, Kids { total: 1, paused: 1, ..Kids::default() });
        assert!(!r.work.own && !r.work.out);
        // Claude busy after its turn: own whatever the kids (no A4).
        let p = claude(&[("@agent_state", "running"), ("@agent_turn_end", "300 - loud"), ("@agent_workflow", "wf")]);
        let mut r = build(&base(&p), Some(&h("busy", 301_000)), &PauseFiles::default(), NOW);
        apply_kids(&mut r, Kids { total: 1, running: 1, ..Kids::default() });
        assert!(r.work.own && r.work.out);
        assert!(!r.approx.contains(&A4.to_string()));
        // Claude busy during an open turn is the turn, not own work.
        let r = b(&claude(&[("@agent_state", "running")]), Some(h("busy", 999_000)));
        assert!(!r.work.own && !r.work.out);
        // cua: tail always, live only with an open turn.
        let r = b(&[("@agent_state", "running"), ("@agent_cua", "Safari")], None);
        assert!(r.work.cua_live && r.work.cua_tail);
        let r = b(&[("@agent_state", "done"), ("@agent_cua", "Safari")], None);
        assert!(!r.work.cua_live && r.work.cua_tail && !r.work.out);
    }

    #[test]
    fn pause_and_limit() {
        // Case 21: a flag.
        let r = b(&[("@agent_state", "done"), ("@agent_paused", "290")], None);
        assert_eq!((r.pause.flagged_at, r.pause.voided), (Some(290), false));
        // Case 22: voided.
        assert!(b(&[("@agent_state", "done"), ("@agent_paused", "290"), ("@agent_pause_voided", "295")], None).pause.voided);
        // Case 23: the limit's own flag is not a pause flag.
        let r = b(&[("@agent_state", "paused"), ("@agent_limit", "500 seven_day 300"), ("@agent_paused", "300")], None);
        assert_eq!(r.pause.flagged_at, None);
        assert_eq!(r.limit, Some(Limit { resets_at: 500, kind: "seven_day".into(), since: Some(300), lifted_at: None }));
        let r = b(&[("@agent_limit", "500 seven_day 300"), ("@agent_paused", "301")], None);
        assert_eq!(r.pause.flagged_at, Some(301));
        assert_eq!(b(&[("@agent_limit", "500 five_hour 300"), ("@agent_limit_lifted", "400")], None).limit.unwrap().lifted_at, Some(400));
        assert_eq!(b(&[], None).limit, None);
        // in_saved_set: trusted paused.json lists the window (and its pane).
        let files = PauseFiles {
            paused: Some(PausedFile { paused_at: Some(500.0), targets: vec![PausedTarget { window_id: "@1".into(), pane_id: Some("%5".into()) }], kids: vec![] }),
            ..PauseFiles::default()
        };
        let row = |st: &str| {
            let mut r = base(&[("@agent_state", "paused")]);
            r.set("start_time", st);
            r
        };
        assert!(build(&row("400"), None, &files, NOW).pause.in_saved_set);
        assert!(!build(&row("600"), None, &files, NOW).pause.in_saved_set, "paused before this server started");
        let mut other = row("400");
        other.set("panes", "A0%4:40");
        assert!(!build(&other, None, &files, NOW).pause.in_saved_set, "another pane");
    }

    #[test]
    fn bookkeeping() {
        let r = b(
            &[
                ("@agent_state", "idle"),
                ("@agent_since", "900"),
                ("@agent_detail_kind", "done"),
                ("@agent_detail", "replied"),
                ("@agent_progress", "40 tests"),
                ("@agent_progress_eta", "1720"),
                ("@agent_key", "d"),
                ("@agent_slot", "2"),
                ("@agent_seen_at", "950"),
                ("@agent_spawn_id", "s-1"),
            ],
            None,
        );
        assert_eq!(r.since, Some(900));
        assert_eq!(r.detail, Detail { kind: "done".into(), text: "replied".into() });
        assert_eq!((r.progress.as_str(), r.key.as_str(), r.slot.as_str(), r.seen_at), ("40 tests", "d", "2", Some(950)));
        assert_eq!(r.progress_eta, "1720");
        assert_eq!((r.family.spawn_id.as_deref(), r.family.root.as_str(), r.family.parent.as_ref()), (Some("s-1"), "@1", None));
        assert_eq!(r.kids, Kids::default());
        assert_eq!(b(&[("@agent_since", "")], None).since, None);
    }

    #[test]
    fn json_shape_and_fields() {
        let r = b(&claude(&[("@agent_state", "needs-input"), ("@agent_since", "900"), ("@agent_turn_origin", "user t1 -")]), Some(h("waiting", 905_000)));
        let j = Value::Obj(r.fields_json());
        let keys: Vec<&str> = match &j {
            Value::Obj(kv) => kv.iter().map(|(k, _)| k.as_str()).collect(),
            _ => unreachable!(),
        };
        assert_eq!(
            keys,
            [
                "window_id", "session", "window_index", "linked", "hidden", "home", "pane_id", "pane_pid", "pid",
                "agent_session_id", "kind", "harness", "label", "alive", "harness_record", "legacy_state", "turn", "ask",
                "work", "kids", "family", "pause", "limit", "since", "detail", "progress", "progress_eta", "key", "slot", "seen_at", "asleep", "approx",
            ]
        );
        assert!(!keys.contains(&"tracked"));
        assert_eq!(j.get("asleep"), Some(&Value::Null));
        assert_eq!(r.field("asleep.sid"), Some(Value::Null), "known path under a null object");
        // A sleeping tab: {since, sid} from the marker.
        let s = b(&claude(&[("@agent_state", "idle"), ("@agent_asleep", "1700 claude abc-1")]), None);
        assert_eq!(s.asleep, Some(Asleep { since: 1700, kind: "claude".into(), sid: "abc-1".into() }));
        assert_eq!(s.field("asleep.kind"), Some(Value::from("claude")));
        assert_eq!(s.field("asleep.sid"), Some(Value::from("abc-1")));
        assert_eq!(s.field("asleep.since"), Some(Value::Num(1700.0)));
        assert_eq!(j.get("turn").unwrap().get("state").unwrap().as_str(), Some("running"));
        assert_eq!(j.get("ask").unwrap().get("raised").unwrap().as_str(), Some("gate"));
        assert_eq!(j.get("harness_record").unwrap().get("source").unwrap().as_str(), Some("claude-session"));
        assert_eq!(j.get("limit"), Some(&Value::Null));
        // Round-trips through the JSON text.
        assert_eq!(crate::json::parse(&j.to_json()).unwrap(), j);
        // field(): dotted paths, nulls under known paths, unknown paths.
        assert_eq!(r.field("turn.open"), Some(Value::Bool(true)));
        assert_eq!(r.field("kids.paused"), Some(Value::Num(0.0)));
        assert_eq!(r.field("ask.kind"), Some(Value::from("perm")));
        assert_eq!(r.field("window_id"), Some(Value::from("@1")));
        assert_eq!(r.field("limit.kind"), Some(Value::Null), "known path under a null object");
        assert_eq!(r.field("kids.ask.state"), Some(Value::Null));
        assert_eq!(r.field("family.children.0"), Some(Value::Null));
        assert_eq!(r.field("limit.nope"), None);
        assert_eq!(r.field("turn.nope"), None);
        assert_eq!(r.field("nope"), None);
        assert_eq!(r.field(""), None);
        assert_eq!(r.field("turn.open.x"), None);
        let plain = b(&[], None);
        assert_eq!(plain.field("ask.since"), Some(Value::Null));
        assert_eq!(plain.field("harness_record.status"), Some(Value::Null));
    }

    #[test]
    fn limit_parse() {
        assert_eq!(Limit::parse("", ""), None);
        let l = Limit::parse("500 seven_day 300", "").unwrap();
        assert_eq!((l.resets_at, l.kind.as_str(), l.since, l.lifted_at), (500, "seven_day", Some(300), None));
        let l = Limit::parse("x model", "junk").unwrap();
        assert_eq!((l.resets_at, l.since, l.lifted_at), (0, None, Some(0)));
    }
}
