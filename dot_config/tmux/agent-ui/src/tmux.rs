//! The tmux side: which server to talk to, the ONE snapshot call per refresh,
//! and its parse into typed rows. Mirrors agent-roster.py `FMT` / `FIELDS` /
//! `CLIENT_FMT` / `snapshot` / `parse_windows` / `parse_clients`.
//!
//! # Which server
//! By default plain `tmux`, which (like every script here) means `$TMUX`'s
//! socket inside tmux and the default socket outside it. `AGENT_UI_TMUX_SOCKET`
//! (or `agent-ui --socket`) overrides it: a value containing `/` is a socket
//! PATH (`tmux -S`), anything else a socket NAME (`tmux -L`). The shell
//! scripts this crate calls (agent-jump.sh, stash.sh via run-shell, ...) know
//! nothing of that variable, so [`Tmux::script_env`] exports `TMUX=<socket
//! path>,0,0` to them: plain `tmux` honours `$TMUX` when given no -L/-S, which
//! is how a test points agent-jump.sh at a private `tmux -L` server.

use crate::proc::{self, Output, RunError};
use crate::sidebar::mode::Mode;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// The unit separator every multi-field format uses (agent-roster.py `US`).
pub const US: char = '\x1f';
/// The env var naming a non-default tmux server (name, or path with a `/`).
pub const SOCKET_ENV: &str = "AGENT_UI_TMUX_SOCKET";
/// agent-roster.py `tmux()`: every tmux call gives up after 5 s.
pub const TMUX_TIMEOUT: Duration = Duration::from_secs(5);

/// A tmux server other than the ambient one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Socket {
    /// `tmux -L <name>`
    Name(String),
    /// `tmux -S <path>`
    Path(String),
}

impl Socket {
    /// Parse an `AGENT_UI_TMUX_SOCKET` value; "" means none.
    pub fn parse(v: &str) -> Option<Socket> {
        if v.is_empty() {
            None
        } else if v.contains('/') {
            Some(Socket::Path(v.to_string()))
        } else {
            Some(Socket::Name(v.to_string()))
        }
    }

    /// The socket's filesystem path, computed the way tmux does for `-L`:
    /// `realpath(${TMUX_TMPDIR:-/tmp})/tmux-<uid>/<name>`.
    pub fn path(&self) -> PathBuf {
        match self {
            Socket::Path(p) => PathBuf::from(p),
            Socket::Name(n) => {
                let base = std::env::var("TMUX_TMPDIR").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/tmp".into());
                let base = std::fs::canonicalize(&base).unwrap_or_else(|_| PathBuf::from(&base));
                base.join(format!("tmux-{}", uid())).join(n)
            }
        }
    }
}

/// The env changes that give a child a UTF-8 LC_CTYPE without touching its
/// collation: empty when the effective LC_CTYPE (LC_ALL > LC_CTYPE > LANG)
/// already names UTF-8.
///
/// Why: a tmux client with no `$TMUX` and a non-UTF-8 locale prints US as
/// `_`, so agent-jump.sh's `client_info` and `list` (both US-split by awk)
/// see nothing, e.g. from the WezTerm sidebar under LC_ALL=C. We cannot
/// pass `-u` to the script's own tmux calls, so we fix its locale instead.
/// LC_ALL would override LC_CTYPE, so a non-UTF-8 LC_ALL is unset and its
/// value kept for LC_COLLATE and LC_NUMERIC: the script's `sort` must
/// still order like our in-process [`crate::model::needs_order`], which
/// collates by the inherited locale.
pub fn utf8_ctype_env(get: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, Option<String>)> {
    let set = |k: &str| get(k).filter(|v| !v.is_empty());
    let is_utf8 = |v: &str| {
        let v = v.to_ascii_lowercase();
        v.contains("utf-8") || v.contains("utf8")
    };
    let effective = set("LC_ALL").or_else(|| set("LC_CTYPE")).or_else(|| set("LANG")).unwrap_or_else(|| "C".into());
    if is_utf8(&effective) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(all) = set("LC_ALL") {
        out.push(("LC_ALL", None));
        out.push(("LC_COLLATE", Some(all.clone())));
        out.push(("LC_NUMERIC", Some(all)));
    }
    out.push(("LC_CTYPE", Some("en_US.UTF-8".into())));
    out
}

/// The real uid (`getuid(2)`).
pub fn uid() -> u32 {
    extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { getuid() }
}

/// A handle on one tmux server. Cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct Tmux {
    pub socket: Option<Socket>,
}

impl Tmux {
    /// The server named by `AGENT_UI_TMUX_SOCKET`, else the ambient one.
    pub fn from_env() -> Tmux {
        Tmux { socket: std::env::var(SOCKET_ENV).ok().as_deref().and_then(Socket::parse) }
    }

    pub fn with_socket(socket: Option<Socket>) -> Tmux {
        Tmux { socket }
    }

    /// `tmux -u [-L name | -S path]`.
    ///
    /// `-u` matters outside tmux (the WezTerm sidebar): a tmux client whose
    /// locale is not UTF-8 and that has no `$TMUX` rewrites every non-ASCII
    /// byte AND the US separator in command output as `_`, which would drop
    /// every snapshot row. Inside tmux ($TMUX set) it is a no-op.
    pub fn command(&self) -> Command {
        let mut c = Command::new("tmux");
        c.arg("-u");
        match &self.socket {
            Some(Socket::Name(n)) => {
                c.args(["-L", n]);
            }
            Some(Socket::Path(p)) => {
                c.args(["-S", p]);
            }
            None => {}
        }
        c
    }

    /// Prepare the environment of a script that calls plain `tmux`
    /// (agent-jump.sh): point it at this server (see module docs), and give
    /// it a UTF-8 LC_CTYPE when the inherited one is not ([`utf8_ctype_env`]).
    pub fn script_env(&self, cmd: &mut Command) {
        if let Some(s) = &self.socket {
            cmd.env("TMUX", format!("{},0,0", s.path().display()));
            cmd.env_remove("TMUX_PANE");
        }
        for (k, v) in utf8_ctype_env(|k| std::env::var(k).ok()) {
            match v {
                Some(v) => cmd.env(k, v),
                None => cmd.env_remove(k),
            };
        }
    }

    /// agent-roster.py `tmux(*args)`: run one tmux command line (may contain
    /// `;` separators) with the 5 s deadline.
    pub fn run<S: AsRef<std::ffi::OsStr>>(&self, args: &[S]) -> Result<Output, RunError> {
        let mut c = self.command();
        c.args(args);
        proc::run(c, None, TMUX_TIMEOUT)
    }

    /// agent-roster.py `run_bg`: hand a shell command to the tmux server
    /// (`run-shell -b`), so it outlives this process. Fire and forget.
    pub fn run_bg(&self, shell_cmd: &str) {
        let _ = self.run(&["run-shell", "-b", shell_cmd]);
    }

    /// agent-roster.py `snapshot`: every window and every client in ONE
    /// round trip → stdout, or "" when tmux failed (no server, timeout).
    pub fn snapshot_text(&self) -> String {
        self.try_snapshot_text().unwrap_or_default()
    }

    /// [`snapshot_text`](Self::snapshot_text), but None when the call failed
    /// (non-zero exit, timeout, no server) instead of "". (2026-10-22) A
    /// failed call used to look exactly like an empty server, so a UI's
    /// tick blanked its view, wiped its provisional slots and unbound its
    /// client on one busy or restarting server; a UI keeps its last
    /// snapshot on None.
    pub fn try_snapshot_text(&self) -> Option<String> {
        match self.run(&["list-windows", "-a", "-F", &fmt(), ";", "list-clients", "-F", &client_fmt()]) {
            Ok(o) if o.ok() => Some(o.stdout),
            _ => None,
        }
    }

    /// [`snapshot_text`](Self::snapshot_text) parsed, every status derived
    /// live, once ([`Snapshot::parse_live`]: the harness and pause files too).
    pub fn snapshot(&self) -> Snapshot {
        Snapshot::parse_live_on(&self.snapshot_text(), &self.server_socket())
    }

    /// [`try_snapshot_text`](Self::try_snapshot_text) parsed and derived
    /// live: None when the call failed (keep the last snapshot).
    pub fn try_snapshot(&self) -> Option<Snapshot> {
        self.try_snapshot_text().map(|t| Snapshot::parse_live_on(&t, &self.server_socket()))
    }

    /// This server's socket file: the explicit socket's, else the ambient
    /// one (`$TMUX`'s, else tmux's default; agent-state's rule). What a
    /// codex record's `tmux_socket` must name to answer for its windows.
    pub fn server_socket(&self) -> PathBuf {
        match &self.socket {
            Some(s) => s.path(),
            None => agent_state::tmux::Tmux::with_socket(None).socket_path(),
        }
    }
}

/// agent-roster.py `FIELDS`, plus `stash_origin` (stash.sh's `@stash_origin`,
/// the session a parked tab came from; the menu shows it), `slot` (the
/// watcher's `@agent_slot`, the agent's sticky number key) and `pending`
/// (agent-tab-indicator.sh's `@agent_pending`: a needs-input prompt the user
/// went to answer, whose turn has not resumed yet), `key` (the menu's
/// `@agent_key`, the agent's lifetime letter) and `mru_cur` / `mru_prev`
/// (the GLOBAL `@agent_mru_cur` / `@agent_mru_prev`: the agent windows a
/// client last landed on, for the menu's ⌥W "last agent"; like
/// `@agent_blink`, every row carries the same value), and `home`
/// (spaces' `@space_home` "1": a space's landing window, never an agent row
/// nor counted in the sidebar), and the SESSION options `space_index`
/// (`@space_index`, space.sh's number for a visible space: its ⌘N) and
/// `space_hidden` (`@space_hidden` "1"): a window row's format resolves a
/// user option through its session, so every row of a session carries its
/// session's values and the sidebar's spaces list costs no extra call.
/// `space_color` (the session's `@space_color`, space.sh's `#rrggbb` for the
/// space) rides the same way, and `stash_sel` (stash.sh's `@stash_sel`: the
/// window is in prefix v's range selection), and `pane_flags` ([`PANE_FLAGS`]:
/// one token per pane, so a space's DASHBOARD pane (`@space_dash_pane`) is
/// never counted, captured, closed or focused), and `rollout`
/// (`@agent_rollout`: a Codex agent's rollout path, which the sidebar reads
/// for its live activity blurb), and `paused` (agent-pause.py's
/// `@agent_paused`: the window is in the pause key's saved set; see
/// [`crate::model::paused_state`]), and `pinned` (`@agent_pinned`: the
/// sidebar's PINNED section, [`crate::pins`]) with `session_id` (the tab
/// hook's `@agent_session_id`, a Codex agent's session: what a pin is kept
/// by across a restore), and `pin_key` (`@pin_key`: a pinned agent's ⌥W digit,
/// [`crate::pins::pin_keys`]), and a PENDING SPACE's window options
/// (space.sh `ask-claude`, docs/spaces.md "Pending spaces"): `pending_space`
/// (`@pending_space`, the space number N its claude holds), `pending_request`
/// (`@pending_request`, the words typed into the picker) and `pending_color`
/// (`@pending_color`, the colour space N will have), and `ask_bg`
/// (`@agent_ask_bg`: agent-tab-indicator.sh's ASKS WHILE WORK IS OUT, a
/// needs-input raised by a turn that ended asking while its background work
/// is still out), and `limit` / `limit_lifted` (the indicator's
/// `@agent_limit` `"<resets_at> <type> <since>"` and `@agent_limit_lifted`
/// `<epoch>`: a RATE-LIMITED agent, [`crate::model::Limit`]), and `harness`
/// (`@agent_harness`: the harness running the agent when `@agent_kind` does
/// not say it, `abby` today; [`crate::model::Harness`]), and `thread_at`
/// (`@thread_at`: when Mack last prompted the window himself, stamped by
/// agent-tab-indicator.sh; the sidebar's dormant spaces and idle fold), and
/// `stash_frozen` / `stash_cold` (stash.sh's `@stash_frozen`: a parked
/// tab whose foreground jobs it stopped; `@stash_cold`: such a tab after a
/// restart, its process gone and its command kept: the Parked rows' state,
/// [`crate::view::Parked`]), and `stash_wake` (stash.sh's `@stash_wake`:
/// a SNOOZED stash window's wake epoch; snooze.sh brings it back then), and
/// the KIDS' derived link (external subagents of any harness, written by the
/// shell reconciler; the FOLDING trusts only it, never `@agent_parent`):
/// `child` (`@agent_child`: the live parent's window id, on a child). (A
/// parent's counts are the status library's, from the parent links: its
/// record's `kids`, [`crate::model::Kids`].) Then the library's two inputs
/// in the slots the reconciler's `@agent_kids` / `@agent_kids_ask` had:
/// `ask_from` (`@agent_ask_from`) and `pause_voided` (`@agent_pause_voided`).
/// Then the RAW link, `parent` (`@agent_parent`) and `spawn_id`
/// (`@agent_spawn_id`, agent-spawn's child): read ONLY by the letter
/// allocator ([`crate::menu::letters::of_view`]: a child holds no pool
/// letter from its birth on, before the reconciler's `@agent_child`, and
/// while its parent is parked). Nothing else trusts them. Then
/// agent-spawn's child options, for drawing only: `spawn_task`
/// (`@agent_spawn_task`, the one-line task title a kid row shows),
/// `spawn_result` (`@agent_spawn_result`, `ready` / `read`: its ✓ green or
/// dim) and `kid_orphan` (`@agent_kid_orphan`, the old parent's label on an
/// ex-child: its `↳ (parent gone)` tag). Last, `snooze_back`
/// (`@snooze_back`: the epoch a SNOOZED tab woke and came back by itself,
/// set by snooze.sh's wake paths on agent and shell windows alike, unset by
/// tmux's hooks once Mack lands on the window: the sidebar's peach `󰀠 back`
/// mark, [`crate::view::Agent::back`]). Then `progress` (`@agent_progress`
/// `"<pct> <epoch> <turn_start> <until|-> <label>"`: the agent's own % done
/// report, [`crate::progress::Report`]) and `turn_start`
/// (`@agent_turn_start`, when its current turn began: how long a turn has
/// gone without a report). Last, the rest of what the status library reads
/// (contract section 2.1), so a refresh stays ONE tmux call: `start_time`
/// (`#{start_time}`, the server's start: paused.json's trust rule),
/// `turn_end`, `turn_result`, `turn_origin`, `bg_owner`, `kids_hold`,
/// `kid_since`, `seen_at` (`@agent_*` of the same names), and `asleep`
/// (`@agent_asleep` `"<epoch> <kind> <sid>"`: agent-sleep.sh ended the
/// tab's agent process; the sidebar's sleep icon, [`crate::view::Agent::asleep`],
/// and a sleeping pin's session id, [`crate::pins`]). Last of all
/// `kept` (`@agent_kept`: a KEPT tab, the epoch it was kept or last
/// confirmed; the sidebar's KEPT section, [`crate::pins`] and kept.sh) and
/// `kept_asked` (`@agent_kept_asked`, the keep it last asked about). Last,
/// `progress_eta` (`@agent_progress_eta`: the progress report's ETR as a
/// deadline, unix seconds, [`crate::progress::Report::eta`]). Then, after
/// `turn_next`, `progress_seed` (`@agent_progress_seed`: `1` while the
/// report is tmux-mcp's SEED, a job's 0% placeholder with agent-time's
/// ETR, not the agent's own report: [`crate::progress::Report::seed`]).
/// Last of all `settle` (`@agent_settle`: the agent's SAFE TO SETTLE line
/// and its recommendation, [`crate::view::SettleRec`]: the inbox shelf's
/// SETTLE block). After it, `pane_cmds` (`agent_state::tmux::PANE_CMDS`:
/// every pane's `pane_current_command`, sanitized at the source, so plain):
/// the library's AGENT SLEEP liveness test for the harnesses with no
/// session file (a sleeping codex tab's pane runs the viewer; a woken one,
/// codex), read only by [`crate::status`]. Last of all `progress_hooked`
/// (`@agent_progress_hooked`: codex-progress-hook's mark that a Codex tab's
/// progress hooks are live, so its missing report reads `?%`:
/// [`Window::progress_hooked`], [`crate::progress::enforced`]). After it,
/// `tab_busy` (`@tab_busy`, `"<verb> <epoch>"`: scripts/tab-busy-lib.sh's
/// mark while a script parks, closes, ... the tab, [`crate::view::Busy`])
/// and `born` (`@agent_born`, agent-birth.conf's: a tab born an agent whose
/// agent has not shown up yet, [`crate::view::Agent::starting`]).
/// Last, `ask_open` (`@agent_ask_open`: an ask he has seen and not answered,
/// the library's `owed`). After it, `goal` (`@agent_goal`: the name of the
/// goal agent-time's ETR is for, [`crate::view::Agent::goal_now`]; free
/// text, so guarded and scrubbed; "" = none). Last of all `master`
/// (`@agent_master` "1": Mack's one permanent master agent, master.sh's
/// window in the hidden `master` session, which [`Snapshot`] keeps apart
/// from every other window: [`Snapshot::master`]).
/// [`Window::raw`] carries every one of them to [`crate::status`].
pub const FIELDS: [&str; 81] = [
    "session", "index", "id", "name", "state", "summary", "workflow", "cua", "since", "last_attached",
    "blink", "stash_label", "stash_session", "stash_ts", "active", "panes", "path", "kind", "detail_kind",
    "detail", "stash_origin", "slot", "pending", "key", "mru_cur", "mru_prev", "home", "space_index",
    "space_hidden", "space_color", "stash_sel", "pane_flags", "rollout", "paused", "pinned", "session_id",
    "pin_key", "pending_space", "pending_request", "pending_color", "ask_bg", "limit", "limit_lifted",
    "harness", "thread_at", "stash_frozen", "stash_cold", "stash_wake", "child", "ask_from", "pause_voided",
    "parent", "spawn_id", "spawn_task", "spawn_result", "kid_orphan", "snooze_back", "progress", "turn_start",
    "start_time", "turn_end", "turn_result", "turn_origin", "bg_owner", "kids_hold", "kid_since", "seen_at",
    "asleep", "kept", "kept_asked", "progress_eta", "turn_next", "progress_seed", "settle", "pane_cmds",
    "progress_hooked", "tab_busy", "born", "ask_open", "goal", "master",
];

/// The pane option space.sh sets (to 1) on a space home's dashboard pane
/// (space-dash.sh, the 9-row pane above the shell). Such a pane is never an
/// agent, a shell, a count, or a click / capture / close target.
pub const DASH_OPTION: &str = "@space_dash_pane";

/// Every pane of the window as `<flag><pane_index><pane_id>:<pane_pid> `:
/// flag `A` / `p` for the active / another pane, `D` / `d` for a dashboard
/// pane ([`DASH_OPTION`]) that is / is not active; the pid of the pane's
/// process (the pins find an opencode's or a grok's session under it). Only
/// `[ADdp%:0-9 ]` is printed, so it needs no guard. Verified on tmux 3.7: a
/// `#{P:}` loop in a `list-windows` format resolves pane options per pane.
/// The loop's order is tmux's internal one (pane creation, not
/// `pane_index`), so the index rides along and [`parse_pane_flags`] sorts
/// by it.
pub const PANE_FLAGS: &str =
    "#{P:#{?#{@space_dash_pane},#{?pane_active,D,d},#{?pane_active,A,p}}#{pane_index}#{pane_id}:#{pane_pid} }";

/// The tmux format of each FIELDS entry, in order. (`#{pane_current_path}`
/// is printed by [`path_format`], dashboard-aware.)
pub const FORMATS: [&str; 81] = [
    "#{session_name}", "#{window_index}", "#{window_id}", "#{window_name}", "#{@agent_state}",
    "#{@agent_summary}", "#{@agent_workflow}", "#{@agent_cua}", "#{@agent_since}", "#{session_last_attached}",
    "#{@agent_blink}", "#{@stash_label}", "#{@stash_session}", "#{@stash_ts}", "#{window_active}",
    "#{window_panes}", "#{pane_current_path}", "#{@agent_kind}", "#{@agent_detail_kind}", "#{@agent_detail}",
    "#{@stash_origin}", "#{@agent_slot}", "#{@agent_pending}", "#{@agent_key}", "#{@agent_mru_cur}",
    "#{@agent_mru_prev}", "#{@space_home}", "#{@space_index}", "#{@space_hidden}", "#{@space_color}", "#{@stash_sel}",
    PANE_FLAGS, "#{@agent_rollout}", "#{@agent_paused}", "#{@agent_pinned}", "#{@agent_session_id}",
    "#{@pin_key}", "#{@pending_space}", "#{@pending_request}", "#{@pending_color}", "#{@agent_ask_bg}",
    "#{@agent_limit}", "#{@agent_limit_lifted}", "#{@agent_harness}", "#{@thread_at}", "#{@stash_frozen}",
    "#{@stash_cold}", "#{@stash_wake}", "#{@agent_child}", "#{@agent_ask_from}", "#{@agent_pause_voided}",
    "#{@agent_parent}", "#{@agent_spawn_id}", "#{@agent_spawn_task}", "#{@agent_spawn_result}", "#{@agent_kid_orphan}",
    "#{@snooze_back}", "#{@agent_progress}", "#{@agent_turn_start}",
    "#{start_time}", "#{@agent_turn_end}", "#{@agent_turn_result}", "#{@agent_turn_origin}", "#{@agent_bg_owner}",
    "#{@agent_kids_hold}", "#{@agent_kid_since}", "#{@agent_seen_at}",
    "#{@agent_asleep}", "#{@agent_kept}", "#{@agent_kept_asked}", "#{@agent_progress_eta}", "#{@agent_turn_next}",
    "#{@agent_progress_seed}", "#{@agent_settle}", agent_state::tmux::PANE_CMDS, "#{@agent_progress_hooked}",
    "#{@tab_busy}", "#{@agent_born}", "#{@agent_ask_open}", "#{@agent_goal}", "#{@agent_master}",
];

/// Ends each path in the dashboard case of [`path_format`] (a private-use
/// code point, like the stand-ins).
pub const PATH_SEP: char = '\u{E01E}';

/// The `path` field: the active pane's cwd, unless the active pane is a
/// dashboard; then every other pane's `<pane_index> <cwd>`, each ended by
/// [`PATH_SEP`], of which [`dash_path`] keeps the lowest index's (the
/// shell under the dashboard, where spaces.conf's hook puts focus).
pub fn path_format() -> String {
    let g = guarded("#{pane_current_path}");
    format!("#{{?#{{{DASH_OPTION}}},#{{P:#{{?#{{{DASH_OPTION}}},,#{{pane_index}} {g}{PATH_SEP}}}}},{g}}}")
}

/// The printed `path` field → the path: as is, or in the dashboard case
/// ([`PATH_SEP`] present) the lowest-indexed other pane's.
pub fn dash_path(field: &str) -> String {
    if !field.contains(PATH_SEP) {
        return field.to_string();
    }
    field
        .split(PATH_SEP)
        .filter_map(|e| e.split_once(' '))
        .filter_map(|(i, p)| i.parse::<u32>().ok().map(|i| (i, p)))
        .min_by_key(|(i, _)| *i)
        .map(|(_, p)| p.to_string())
        .unwrap_or_default()
}

/// One pane of a window row ([`PANE_FLAGS`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pane {
    /// `%N`.
    pub id: String,
    /// `pane_index`.
    pub index: u32,
    pub active: bool,
    /// A dashboard pane ([`DASH_OPTION`]).
    pub dash: bool,
    /// `pane_pid` (None from an older token without it).
    pub pid: Option<i32>,
}

/// [`PANE_FLAGS`]' output → the panes in `pane_index` order; tokens that
/// are not `<flag><digits>%<digits>[:<digits>]` are skipped.
pub fn parse_pane_flags(s: &str) -> Vec<Pane> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut v: Vec<Pane> = s
        .split_whitespace()
        .filter_map(|t| {
            let (flag, rest) = (t.chars().next()?, t.get(1..)?);
            let (index, num) = rest.split_once('%')?;
            let (num, pid) = match num.split_once(':') {
                Some((n, p)) if digits(p) => (n, p.parse::<i32>().ok()),
                Some(_) => return None,
                None => (num, None),
            };
            if !digits(index) || !digits(num) {
                return None;
            }
            let (active, dash) = match flag {
                'A' => (true, false),
                'p' => (false, false),
                'D' => (true, true),
                'd' => (false, true),
                _ => return None,
            };
            Some(Pane { id: format!("%{num}"), index: index.parse().ok()?, active, dash, pid })
        })
        .collect();
    v.sort_by_key(|p| p.index);
    v
}

/// Stand-ins tmux writes for a newline / US inside a field value (Unicode
/// private-use code points), so free text can never split a row or add a
/// field. [`restore`] maps them back. A value that really contains one of
/// these code points is read as a newline / US; nothing writes them.
pub const LF_STANDIN: char = '\u{E00A}';
pub const US_STANDIN: char = '\u{E01F}';

/// Fields that are always tmux-generated digits / ids, never free text.
/// (`@agent_slot` is a user option, so anyone can set it to anything: it is
/// guarded like free text and parsed strictly, [`parse_slot`].) [`WIDE_FORMAT`]
/// prints only `1`s, and a loop (`#{P:…}`) cannot be wrapped in the guard's
/// `s/` modifiers anyway.
const PLAIN_FIELDS: [&str; 9] = ["#{window_index}", "#{window_id}", "#{session_last_attached}", "#{window_active}",
    "#{window_panes}", PANE_FLAGS, WIDE_FORMAT, "#{start_time}", agent_state::tmux::PANE_CMDS];

/// The client row's WIDE flag ([`Status::wide`]): one `1` per pane of the
/// client's current window whose pane option `@pdfpane` (pdfpane.nvim's
/// sixel split) or `@sidebar_compact` (any other wide viewer that opts in)
/// is true, so "" when none is. Verified on tmux 3.7: in a `list-clients`
/// (and `display-message -c`) format, `#{P:…}` loops over the panes of the
/// client's CURRENT window, each pane's options resolved in turn.
///
/// "True" is exactly `1`, `on`, `true` or `yes` (any case: the `m/ri:`
/// match): a bare `#{?#{@pdfpane},…}` would count every value but "" and
/// "0" as true, `off`, `false` and `no` included. Verified live on tmux
/// 3.7, inside the loop: 1 / on / true / yes / YES / On print `1`; 0 / off
/// / false / no / "" / unset print nothing.
///
/// A HIDDEN viewer is no viewer: `@pdfpane` counts only while the window
/// option `@pdfpane_hidden` (ccpage's ⌥U parks the pane) is off, or the
/// window is nvim's (`@pdfpane_nvim`, which the hide flag never touches),
/// so ⌥U turns the sidebar full and ⌥U again compact. `@sidebar_compact`
/// is not affected. tmux.conf's `@hop_mode` holds the same test.
pub const WIDE_FORMAT: &str = "#{P:#{?#{&&:#{m/ri:^(1|on|true|yes)$,#{@pdfpane}},#{!:#{&&:#{@pdfpane_hidden},#{!:#{@pdfpane_nvim}}}}},1,}#{?#{m/ri:^(1|on|true|yes)$,#{@sidebar_compact}},1,}}";

/// `#{name}` → `#{s/<LF>/<LF_STANDIN>/:#{s/<US>/<US_STANDIN>/:name}}`.
/// Verified on tmux 3.7: the `s/` modifier matches raw control bytes.
pub fn guarded(format: &str) -> String {
    if PLAIN_FIELDS.contains(&format) {
        return format.to_string();
    }
    let name = format.trim_start_matches("#{").trim_end_matches('}');
    format!("#{{s/\n/{LF_STANDIN}/:#{{s/{US}/{US_STANDIN}/:{name}}}}}")
}

/// One field as tmux printed it → its real value.
pub fn restore(field: &str) -> String {
    if field.contains([LF_STANDIN, US_STANDIN]) {
        field.replace(LF_STANDIN, "\n").replace(US_STANDIN, &US.to_string())
    } else {
        field.to_string()
    }
}

/// The window-row format: FORMATS joined by US, every free-text field
/// [`guarded`]. agent-roster.py's FMT is the unguarded first 20 fields; it
/// lost any window whose summary, label, detail or cwd held a newline or US,
/// while agent-jump.sh still listed it.
pub fn fmt() -> String {
    FORMATS
        .iter()
        .map(|f| if *f == "#{pane_current_path}" { path_format() } else { guarded(f) })
        .collect::<Vec<_>>()
        .join(&US.to_string())
}

/// Client rows ride in the same call. agent-roster.py `CLIENT_FMT` plus two:
/// `"" US client US tty US window_id US session US @spaces US @strip_scope
/// US @space_hidden US client_pid`. `@spaces` and `@strip_scope` are GLOBAL
/// options and `@space_hidden` the client's session's (the sidebar's scope,
/// [`crate::view::Scope`]): a client-context format resolves them through
/// the client's session (to the global value), so they cost no extra call.
/// `client_pid` lets the sidebar watch its client process exit.
/// Then [`STATUS_FORMATS`]: the client's key table (`prefix` / `jump`) and
/// the GLOBAL options the sidebar's status block shows in place of the
/// hidden status line (usage, the stale-save mark, the open-sidebar count).
/// Starts with an empty field and has 9 + [`STATUS_FORMATS`] fields where a
/// window row has [`FIELDS`]' 81, so the two parsers can never take each other's rows.
pub const CLIENT_TAG: &str = "client";

/// The client row's tail, in [`Status`] field order: what the sidebar draws
/// instead of status-right, read in the same one call (no script runs).
pub const STATUS_FORMATS: [&str; 52] = [
    "#{client_key_table}", "#{@sidebar_open}", "#{@sidebar_pids}", "#{@resurrect_stale}",
    "#{@codex_session_text}", "#{@codex_session_color}", "#{@codex_weekly_text}", "#{@codex_weekly_color}",
    "#{@codex_scoped_icon}", "#{@codex_scoped_text}", "#{@codex_scoped_color}", "#{@codex_account_label}",
    "#{@codex_provider_label}", "#{status}",
    // The usage meters' numbers ([`Meter`]), per window: session, weekly, scoped.
    "#{@codex_session_used}", "#{@codex_session_expected}", "#{@codex_session_delta}", "#{@codex_session_resets}",
    "#{@codex_session_members}",
    "#{@codex_weekly_used}", "#{@codex_weekly_expected}", "#{@codex_weekly_delta}", "#{@codex_weekly_resets}",
    "#{@codex_weekly_members}",
    "#{@codex_scoped_used}", "#{@codex_scoped_expected}", "#{@codex_scoped_delta}", "#{@codex_scoped_resets}",
    "#{@codex_scoped_members}",
    // notify.sh's toasts (up to 4 RS-separated records, each `seq TAB
    // epoch_ms TAB kind TAB ttl TAB client TAB text [TAB title]`) and the
    // open sidebars' clients, beside `@sidebar_pids`.
    "#{@toast}", "#{@sidebar_clients}",
    // The columns the sidebars take from the WezTerm row (popups centre on it).
    "#{@sidebar_width}",
    // When this server started (epoch seconds): window ids restart at @0 in
    // a new server, so the pause banner trusts a saved id only from a pause
    // made since ([`crate::sidebar::pause`]).
    "#{start_time}",
    // The stale-agent sweep's threshold in seconds (docs/agent-roster.md
    // "Stale agents"; [`crate::view::stale_after`]): "" = the default.
    "#{@agent_stale_after}",
    // Mack's rate-limit auto-resume setting (`agent-pause.py limit-auto`):
    // "off" turns it off; anything else, unset included, is on. The
    // sidebar's rate-limit banner says which.
    "#{@agent_limit_autoresume}",
    // Whether the active account has a session (5h) window at all: "1" yes,
    // "0" none (a weekly-only account: the sidebar drops its S meter), ""
    // unknown (another account's block, an older publisher): as "1".
    "#{@codex_session_limit}",
    // Hours without a prompt from Mack before an all-idle space folds to its
    // header and an idle agent into its space's idle line ("" = the default,
    // 4; `0` = never; [`crate::view::fold_after`]).
    "#{@space_fold_hours}",
    // The sidebar's width mode ([`crate::sidebar::mode`]) for the client's
    // CURRENT window: its pin (a window option, resolved through the
    // client's window) and whether it holds a wide viewer.
    "#{@sidebar_mode_pin}",
    WIDE_FORMAT,
    // A full-mode sidebar's columns, as the leading sidebar published them
    // for tmux.conf.tmpl's hop pre-size ([`crate::sidebar::status::COLS_FULL`]).
    "#{@sidebar_cols_full}",
    // The sidebar's body, a GLOBAL: `inbox` (by state) or the by-space view
    // (anything else; [`crate::bands::View::of`]).
    "#{@sidebar_view}",
    // Days a KEPT tab waits before it asks "still need this?" (a GLOBAL;
    // "" = the default, 3; `0` = never; [`crate::view::kept_ask_after`]).
    "#{@kept_ask_days}",
    // The narrow modes' columns (GLOBALs tmux.conf.tmpl sets from
    // wezterm.lua's STRIP_COMPACT_COLS / STRIP_RAIL_COLS): a full sidebar
    // drawn at one of them is mid-switch, not a full width to publish.
    "#{@sidebar_cols_compact}", "#{@sidebar_cols_rail}",
    // OpenAI Codex's usage (codex-pool sync --publish, GLOBALs; "" = no
    // data): its short (5 h) and long (weekly) windows, each percent used,
    // percent the pace expects by now and its reset epoch; whether the
    // reading is stale ("1": older than 30 min, or none) and whether Codex
    // is worth showing at all ("1": used in the last 6 h, the default
    // harness, or a Codex tab waiting on its limit). [`Status::oai`].
    "#{@oai_session_used}", "#{@oai_session_expected}", "#{@oai_session_resets}",
    "#{@oai_weekly_used}", "#{@oai_weekly_expected}", "#{@oai_weekly_resets}",
    "#{@oai_stale}", "#{@oai_show}",
];

/// One usage window's numeric options (`@codex_<w>_used`, `_expected`,
/// `_delta`, `_resets`, `_members`), raw; "" when unset (the sidebar then
/// parses `@codex_<w>_text`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meter {
    pub used: String,
    pub expected: String,
    pub delta: String,
    pub resets: String,
    pub members: String,
}

/// A full client row's field count.
pub const CLIENT_FIELDS: usize = 9 + STATUS_FORMATS.len();

pub fn client_fmt() -> String {
    let mut v: Vec<String> = ["", CLIENT_TAG, "#{client_tty}", "#{window_id}"].map(String::from).to_vec();
    v.extend(["#{session_name}", "#{@spaces}", "#{@strip_scope}", "#{@space_hidden}"].map(guarded));
    v.push("#{client_pid}".into());
    v.extend(STATUS_FORMATS.map(guarded));
    v.join(&US.to_string())
}

/// The status-line values a client row carries ([`STATUS_FORMATS`]), raw
/// ("" = unset, or an older, shorter row).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// `#{client_key_table}`: "root", "prefix", "jump" (UB's ⌥W table), ...
    pub key_table: String,
    /// `@sidebar_open`: how many sidebars are open (the sidebar keeps it).
    pub sidebar_open: String,
    /// `@sidebar_pids`: the open sidebars' pids, space-separated.
    pub sidebar_pids: String,
    /// `@resurrect_stale`: "2h" (the last save's age), "refused", or "".
    pub resurrect_stale: String,
    pub session_text: String,
    pub session_color: String,
    pub weekly_text: String,
    pub weekly_color: String,
    pub scoped_icon: String,
    pub scoped_text: String,
    pub scoped_color: String,
    pub account_label: String,
    pub provider_label: String,
    /// The `status` option as the client's session sees it ("on", "off", "2"…).
    pub status_line: String,
    /// The meters' numbers: session, weekly, scoped.
    pub meters: [Meter; 3],
    /// `@toast`: notify.sh's recent toasts, raw (`status::Toast::parse_all`).
    pub toast: String,
    /// `@sidebar_clients`: the open sidebars' clients, word for word beside
    /// `@sidebar_pids` (`-`: none resolved yet).
    pub sidebar_clients: String,
    /// `@sidebar_width`: the leading sidebar's columns plus WezTerm's divider
    /// (tmux.conf.tmpl's `@popup_x` reads it); "" when unset.
    pub sidebar_width: String,
    /// `#{start_time}`: when the server started (epoch seconds), raw.
    pub server_start: String,
    /// `@agent_stale_after`: the stale-agent sweep's threshold (seconds),
    /// raw; "" when unset ([`crate::view::stale_after`]).
    pub stale_after: String,
    /// `@agent_limit_autoresume`, raw ("" = unset: on).
    pub limit_autoresume: String,
    /// `@codex_session_limit`, raw: "1" the active account has a session
    /// window, "0" it has none (weekly-only), "" unknown ([`Status::no_session_limit`]).
    pub session_limit: String,
    /// `@space_fold_hours`, raw ("" = unset: the default).
    pub fold_hours: String,
    /// The client's current window's `@sidebar_mode_pin`
    /// ([`crate::sidebar::mode::PIN_OPTION`]): None when unset or not a
    /// mode word.
    pub mode_pin: Option<Mode>,
    /// The client's current window holds a wide viewer ([`WIDE_FORMAT`]
    /// printed any `1`): [`crate::sidebar::mode::auto`] shows it compact.
    pub wide: bool,
    /// `@sidebar_cols_full`: a full-mode sidebar's columns as tmux holds
    /// them ([`crate::sidebar::status::COLS_FULL`]); "" when unset.
    pub sidebar_cols_full: String,
    /// `@sidebar_view`, raw ("" = unset: the by-space view;
    /// [`crate::bands::View::of`]).
    pub sidebar_view: String,
    /// `@kept_ask_days`, raw ("" = unset: the default).
    pub kept_ask_days: String,
    /// `@sidebar_cols_compact` / `@sidebar_cols_rail`: the narrow modes'
    /// columns (tmux.conf.tmpl's copies of wezterm.lua's STRIP_*_COLS); ""
    /// when unset. A full sidebar at either width is still mid-switch
    /// ([`crate::sidebar::status::cols_full_value`]).
    pub sidebar_cols_compact: String,
    pub sidebar_cols_rail: String,
    /// OpenAI Codex's usage meters' numbers (`@oai_session_*`,
    /// `@oai_weekly_*`: used, expected, resets; `delta` and `members`
    /// stay ""): its 5 h window, its weekly one.
    pub oai: [Meter; 2],
    /// `@oai_stale`, raw: "1" the Codex reading is old or missing.
    pub oai_stale: String,
    /// `@oai_show`, raw: "1" Codex is worth a meter now ([`Status::oai_shown`]).
    pub oai_show: String,
}

impl Status {
    /// Rate-limited agents resume on their own once the limit lifts: on
    /// unless off / 0 / false / no (trimmed, any case), as agent-pause.py
    /// reads it (unset is the default, on).
    pub fn limit_autoresume(&self) -> bool {
        !matches!(self.limit_autoresume.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no")
    }

    fn from_fields(f: &dyn Fn(usize) -> String) -> Status {
        Status {
            key_table: f(0),
            sidebar_open: f(1),
            sidebar_pids: f(2),
            resurrect_stale: f(3),
            session_text: f(4),
            session_color: f(5),
            weekly_text: f(6),
            weekly_color: f(7),
            scoped_icon: f(8),
            scoped_text: f(9),
            scoped_color: f(10),
            account_label: f(11),
            provider_label: f(12),
            status_line: f(13),
            meters: [0, 1, 2].map(|k| {
                let at = 14 + 5 * k;
                Meter { used: f(at), expected: f(at + 1), delta: f(at + 2), resets: f(at + 3), members: f(at + 4) }
            }),
            toast: f(29),
            sidebar_clients: f(30),
            sidebar_width: f(31),
            server_start: f(32),
            stale_after: f(33),
            limit_autoresume: f(34),
            session_limit: f(35),
            fold_hours: f(36),
            mode_pin: Mode::parse(&f(37)),
            wide: f(38).contains('1'),
            sidebar_cols_full: f(39),
            sidebar_view: f(40),
            kept_ask_days: f(41),
            sidebar_cols_compact: f(42),
            sidebar_cols_rail: f(43),
            oai: [0, 1].map(|k| {
                let at = 44 + 3 * k;
                Meter { used: f(at), expected: f(at + 1), resets: f(at + 2), ..Meter::default() }
            }),
            oai_stale: f(50),
            oai_show: f(51),
        }
    }

    /// OpenAI Codex's meters are drawn: `@oai_show` is "1" (trimmed). The
    /// windows with no number are dropped on their own
    /// ([`crate::sidebar::status`]).
    pub fn oai_shown(&self) -> bool {
        self.oai_show.trim() == "1"
    }

    /// The width mode the client's current window shows
    /// ([`crate::sidebar::mode::resolve`]: its pin, else auto).
    pub fn mode(&self) -> Mode {
        crate::sidebar::mode::resolve(self.mode_pin, self.wide)
    }

    /// The active account has NO session window (`@codex_session_limit` is
    /// "0", trimmed): a weekly-only account. "1" and "" (unknown, an older
    /// publisher) keep the session meter.
    pub fn no_session_limit(&self) -> bool {
        self.session_limit.trim() == "0"
    }
}

/// `@agent_progress_hooked` (raw) is the mark of session `sid` (the
/// window's `@agent_session_id`, trimmed; empty: no session, no mark).
pub fn hooked_by(mark: &str, sid: &str) -> bool {
    let mut w = mark.split_whitespace();
    !sid.is_empty() && w.next().is_some_and(|e| e.bytes().all(|b| b.is_ascii_digit())) && w.next() == Some(sid) && w.next().is_none()
}

/// The holding session for parked tabs (agent-roster.py `HOLD`).
pub const HOLD: &str = "stash";

/// The hidden session holding every PENDING SPACE's claude (space.sh
/// `PEND_SESS`, docs/spaces.md "Pending spaces"): the one hidden session the
/// sidebar lists, and only its windows with `@pending_space` set
/// ([`Window::is_pending`]).
pub const PENDING: &str = "pending";

/// One `list-windows -a` row: one (session, window) pair. A window linked into
/// two sessions is two rows with the same `id`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Window {
    pub session: String,
    /// window_index; 0 when tmux printed something unparseable (as Python).
    pub index: u32,
    /// window_id, `@N`.
    pub id: String,
    pub name: String,
    /// The state the window SHOWS, as a word: the status library's `show`
    /// verdict ([`crate::status`]): `failed`, `needs-input` (needs-you,
    /// loud or seen), `running` (working), `paused` (paused or limited),
    /// `done`, `idle`; "" for no agent (a window whose `@agent_state` is
    /// unset: a plain shell, whatever stale `@agent_kind` it still holds).
    /// Every reader sees this one state; none folds its own.
    pub state: String,
    /// @agent_state exactly as tmux printed it. Only [`crate::view::holds_slot`]
    /// reads it (the watcher's slot_active, which it mirrors, reads the raw
    /// state).
    pub raw_state: String,
    pub summary: String,
    /// @agent_workflow / @agent_cua: any non-empty value means set.
    pub workflow: String,
    pub cua: String,
    /// Raw @agent_since (`"<epoch> <state>"`).
    pub since: String,
    /// The epoch at the start of @agent_since, if it is all digits.
    pub since_t: Option<i64>,
    pub last_attached: i64,
    /// Raw @agent_blink (a global option, the same on every row).
    pub blink: String,
    pub stash_label: String,
    pub stash_session: String,
    pub stash_ts: String,
    pub stash_t: Option<i64>,
    pub stash_origin: String,
    /// window_active == "1".
    pub active: bool,
    /// How many panes, dashboard panes ([`DASH_OPTION`]) NOT counted: from
    /// [`PANE_FLAGS`] when the row has them, else window_panes (1 when
    /// unparseable).
    pub panes: u32,
    /// pane_current_path of the window's active pane; when that is a
    /// dashboard, of its lowest-indexed other pane ([`path_format`]).
    pub path: String,
    /// Every pane ([`PANE_FLAGS`]) in `pane_index` order, dashboards
    /// included and marked; empty for a row without the field's tokens
    /// (tests, junk).
    pub pane_list: Vec<Pane>,
    /// @agent_kind: claude | codex | opencode | grok | "".
    pub kind: String,
    /// @agent_detail_kind: perm | ask | fail | done | run | "".
    pub detail_kind: String,
    pub detail: String,
    /// agent-roster.py `label`: @stash_label (parked rows only), else the
    /// summary, else the window name.
    pub label: String,
    /// @agent_slot as stamped by the watcher, when valid ([`parse_slot`]).
    /// Only a stamp: the number a UI shows is [`crate::view::assign_slots`]'s,
    /// which drops stale stamps and fills agents the watcher has not reached.
    pub slot: Option<u32>,
    /// Raw @agent_pending ("" = unset): read only by [`crate::view::holds_slot`]
    /// (the watcher's slot rule); what a pending gate means for the state is
    /// the library's (`ask` / [A2], [`Window::rec`]).
    pub pending: String,
    /// Raw @agent_key: the menu's lifetime letter for this window ("" =
    /// none yet). Only a stamp: the letter shown is
    /// [`crate::menu::letters::assign`]'s.
    pub key: String,
    /// Raw @agent_mru_cur / @agent_mru_prev (global options: the same on
    /// every row): window ids like `@12`, or "".
    pub mru_cur: String,
    pub mru_prev: String,
    /// @space_home is "1": a space's home (landing) window, never an agent.
    pub home: bool,
    /// The window's SESSION's @space_index (1-based, digits only; None when
    /// unset or junk): the space's number, ⌘N.
    pub space_index: Option<u32>,
    /// `@agent_master` "1": the master agent's window ([`Snapshot::master`]).
    pub master: bool,
    /// The window's SESSION has @space_hidden "1" (not a space).
    pub space_hidden: bool,
    /// The window's SESSION's @space_color (space.sh's `#rrggbb`), raw.
    pub space_color: String,
    /// @stash_sel is set: in stash.sh's range selection (prefix v).
    pub stash_sel: bool,
    /// @agent_rollout: a Codex agent's rollout (its transcript) path, as
    /// agent-tab-indicator.sh stashes it; "" for any other.
    pub rollout: String,
    /// Raw @agent_paused (agent-pause.py: `<epoch>` while the window is in
    /// the pause key's saved set; "" = unset). What it means for the state
    /// is the library's (`pause.flagged_at`, `show` paused).
    pub paused: String,
    /// `@agent_pinned`: None when unset; else when it was pinned (epoch
    /// seconds; 0 for a value that is not all digits, still pinned).
    pub pinned: Option<i64>,
    /// `@agent_session_id` (the tab hook's, for a Codex agent), trimmed.
    pub session_id: String,
    /// Raw `@pin_key` ("" = none): a pinned agent's ⌥W digit as stored. Only a
    /// stamp: the number shown is [`crate::pins::pin_keys`]'.
    pub pin_key: String,
    /// `@agent_kept`: None when unset; else when it was kept or last
    /// confirmed (epoch seconds; 0 for a value that is not all digits).
    pub kept: Option<i64>,
    /// `@agent_kept_asked`: the `@agent_kept` value kept.sh's tick last
    /// asked about (digits; None otherwise).
    pub kept_asked: Option<i64>,
    /// `@agent_settle`, trimmed: the agent's own SAFE TO SETTLE line and its
    /// recommendation, as published for it ([`crate::view::SettleRec`]);
    /// "" when unset.
    pub settle: String,
    /// `@agent_progress_hooked` ("<epoch> <session id>") names this
    /// window's own Codex session (`@agent_session_id`, non-empty):
    /// codex-progress-hook marked this tab's Codex hooks live (tmux-mcp asks
    /// for it on the session's first tool event of each turn; its SessionEnd
    /// unsets it), so reporting is enforced there
    /// ([`crate::progress::enforced`]). A mark of another session (a Codex
    /// that died without its SessionEnd, the window's agent since replaced)
    /// or of the old format (an epoch alone) counts as none.
    pub progress_hooked: bool,
    /// `@tab_busy`: the mark a script holds on the tab while it parks,
    /// closes, ... it (scripts/tab-busy-lib.sh); whether it still counts is
    /// [`crate::view::Agent::busy_at`]'s call.
    pub tab_busy: Option<crate::view::Busy>,
    /// `@agent_born` (agent-birth.conf): born an agent then, its process not
    /// seen yet; the watcher unsets it on its first tick (1 s) that sees one.
    pub born: Option<i64>,
    /// `@pending_space`: the space number a pending space's claude holds
    /// (digits, no leading zero; None when unset or junk). Only counts in
    /// the [`PENDING`] session ([`Window::is_pending`]).
    pub pending_space: Option<u32>,
    /// `@pending_request`: what was typed into the new-space picker, raw.
    pub pending_request: String,
    /// `@pending_color`: the `#rrggbb` space N will have, trimmed.
    pub pending_color: String,
    /// `@agent_ask_bg`, trimmed ("" = unset): `1` on a needs-input that a
    /// turn raised by ending with a question while its background work is
    /// still out (agent-tab-indicator.sh, ASKS WHILE WORK IS OUT). A second
    /// word, when a writer knows it, is how much of that work is out
    /// ([`crate::model::ask_bg_count`]).
    pub ask_bg: String,
    /// `@agent_limit` + `@agent_limit_lifted`: None unless the window was
    /// marked rate-limited ([`crate::model::Limit::parse`]). Shown only
    /// while it is paused ([`crate::model::limited`]).
    pub limit: Option<crate::model::Limit>,
    /// `@agent_harness`, trimmed ("" = unset): the harness running the agent
    /// when `@agent_kind` does not name it (`abby`); it wins over `kind`
    /// ([`crate::model::Harness::of`]).
    pub harness: String,
    /// `@thread_at`: when Mack last prompted this window himself (epoch
    /// seconds, digits only; None when unset or junk: a restore, an older
    /// window). agent-tab-indicator.sh stamps it on his own prompts only.
    pub thread_at: Option<i64>,
    /// `@stash_frozen` (stash.sh: per pane, the stopped job's pane index,
    /// pgid, argv and cwd), raw; "" = unset. Set: a parked tab whose
    /// foreground jobs are stopped (unpark `fg`s them).
    pub stash_frozen: String,
    /// `@stash_cold`, raw; "" = unset. Set: a frozen tab after a restart:
    /// its process is gone, its command kept (unpark re-runs it).
    pub stash_cold: String,
    /// `@stash_wake`: a SNOOZED stash window's wake time (epoch seconds,
    /// digits only, trimmed; None when unset or junk).
    pub stash_wake: Option<i64>,
    /// `@agent_child`, when it is a window id (`@N`, never the window's own):
    /// the window is a delegated CHILD (an external subagent) of that live parent, folded under
    /// its parent's card ([`crate::view::ViewModel::kids_split`]). "" = a
    /// plain agent (unset, junk, or its parent is not live).
    pub child: String,
    /// A parent's children as the status library counts them (its record's
    /// `kids`: how many, how many working); None with no child. Set with
    /// [`Window::rec`].
    pub kids: Option<crate::model::Kids>,
    /// `@agent_child` exactly as tmux printed it (not trimmed or checked).
    pub raw_child: String,
    /// `@agent_parent` / `@agent_spawn_id` as printed (trimmed): the raw
    /// link and agent-spawn's identity, for the letter filter only.
    pub raw_parent: String,
    pub spawn_id: String,
    /// `@agent_spawn_task`, raw (agent-spawn writes one sanitized line, at
    /// most 80 chars): the title a kid row shows. "" = unset.
    pub spawn_task: String,
    /// `@agent_spawn_result`, trimmed: `ready` (the parent has not collected
    /// the latest finish), `read`, or "" (none yet).
    pub spawn_result: String,
    /// `@agent_kid_orphan`, trimmed: the old parent's letter (else its window
    /// id) on an ex-child whose parent's agent is gone. "" = none.
    pub kid_orphan: String,
    /// `@snooze_back`: when a SNOOZED tab woke and came back by itself
    /// (epoch seconds; None unless a positive integer, trimmed: unset, junk,
    /// `0`). tmux's hooks unset it once Mack lands on the window.
    pub snooze_back: Option<i64>,
    /// `@agent_turn_start`: when the window's current turn began (epoch
    /// seconds, digits only, trimmed; None when unset or junk).
    pub turn_start: Option<i64>,
    /// `@agent_progress`: the agent's % done report
    /// ([`crate::progress::Report::parse`]); None when unset or malformed.
    /// It stands until the indicator unsets it (a new ask): its
    /// `turn_start` is never compared with the window's (a peer's message
    /// restamps that mid-ask).
    pub progress: Option<crate::progress::Report>,
    /// `@agent_goal`, one scrubbed line: the goal its ETR is for ("" =
    /// none). With one, an overdue ETR may lie before its report
    /// ([`crate::progress::Report::with_goal_eta`]).
    pub goal: String,
    /// The row as the status library reads it: its `tmux::FIELDS` values
    /// (contract 2.1), restored, in the library's order ([`crate::status`]).
    pub raw: agent_state::tmux::RawRow,
    /// The window's Record with every verdict (`rec.v`), derived by the
    /// status library over the whole snapshot ([`crate::status::derive`]).
    /// THE source of every status this crate shows: [`Window::state`],
    /// [`Window::kids`], [`crate::model::Cat::of_show`]... Default (no
    /// record) until derived.
    pub rec: agent_state::record::Record,
}

/// A window id as tmux prints it: `@` and digits.
pub fn is_window_id(s: &str) -> bool {
    s.strip_prefix('@').is_some_and(digits)
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// An @agent_slot value → the slot, when it is VALID by the watcher's rule
/// (agent-tab-watcher.sh `^[1-9][0-9]{0,8}$`): 1 to 9 decimal digits, no
/// leading zero. Empty, 0, `007`, signs, spaces and junk are all None (the
/// watcher reassigns such a window, so we must not keep its number either).
pub fn parse_slot(s: &str) -> Option<u32> {
    if !digits(s) || s.len() > 9 || s.starts_with('0') {
        return None;
    }
    s.parse::<u32>().ok()
}

impl Window {
    /// One row → a Window derived on its own (no family, no harness file,
    /// no pause file, at [`crate::status::now`]), or None unless it has
    /// exactly FIELDS.len() fields. For one window read alone; a snapshot
    /// parses its rows with [`Window::parse_row`] and derives them together.
    pub fn parse(line: &str) -> Option<Window> {
        let mut w = Window::parse_row(line)?;
        crate::status::derive(std::slice::from_mut(&mut w), &[], &Default::default(), crate::status::now());
        Some(w)
    }

    /// One row → a Window NOT yet derived (`rec` default, `state` ""), or
    /// None unless it has exactly FIELDS.len() fields. Stand-ins are
    /// [`restore`]d, so values hold their real newlines / US.
    pub fn parse_row(line: &str) -> Option<Window> {
        let owned: Vec<String> = line.split(US).map(restore).collect();
        if owned.len() != FIELDS.len() {
            return None;
        }
        let p: Vec<&str> = owned.iter().map(String::as_str).collect();
        let num = |s: &str| if digits(s) { s.parse::<i64>().ok() } else { None };
        // (The library's reading: the first whitespace-separated word.)
        let since_word = p[8].split_whitespace().next().unwrap_or("");
        let session = p[0].to_string();
        let parked = session == HOLD;
        let (summary, name, stash_label) = (p[5], p[3], p[11]);
        let pane_list = parse_pane_flags(p[31]);
        let panes = if pane_list.is_empty() {
            num(p[15]).and_then(|n| u32::try_from(n).ok()).unwrap_or(1)
        } else {
            pane_list.iter().filter(|q| !q.dash).count() as u32
        };
        let label = if parked && !stash_label.is_empty() {
            stash_label
        } else if !summary.is_empty() {
            summary
        } else {
            name
        };
        let raw = crate::status::raw_row(&p);
        let goal = crate::text::sanitize(p[79]).split_whitespace().collect::<Vec<_>>().join(" ");
        let w = Window {
            index: num(p[1]).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            id: p[2].into(),
            name: name.into(),
            state: String::new(),
            raw_state: p[4].into(),
            summary: summary.into(),
            workflow: p[6].into(),
            cua: p[7].into(),
            since: p[8].into(),
            since_t: num(since_word),
            last_attached: num(p[9]).unwrap_or(0),
            blink: p[10].into(),
            stash_label: stash_label.into(),
            stash_session: p[12].into(),
            stash_ts: p[13].into(),
            stash_t: num(p[13]),
            active: p[14] == "1",
            panes,
            path: dash_path(p[16]),
            pane_list,
            kind: p[17].into(),
            detail_kind: p[18].into(),
            detail: p[19].into(),
            stash_origin: p[20].into(),
            slot: parse_slot(p[21]),
            pending: p[22].into(),
            key: p[23].into(),
            mru_cur: p[24].into(),
            mru_prev: p[25].into(),
            home: p[26] == "1",
            space_index: parse_slot(p[27]),
            space_hidden: p[28] == "1",
            space_color: p[29].trim().into(),
            stash_sel: !p[30].is_empty(),
            rollout: p[32].trim().into(),
            paused: p[33].into(),
            pinned: Some(p[34].trim()).filter(|s| !s.is_empty()).map(|s| num(s).unwrap_or(0)),
            session_id: p[35].trim().into(),
            pin_key: p[36].trim().into(),
            kept: Some(p[68].trim()).filter(|s| !s.is_empty()).map(|s| num(s).unwrap_or(0)),
            kept_asked: num(p[69].trim()),
            settle: p[73].trim().into(),
            progress_hooked: hooked_by(&p[75], p[35].trim()),
            tab_busy: crate::view::Busy::parse(p[76]),
            born: num(p[77].trim()),
            master: p[80].trim() == "1",
            pending_space: parse_slot(p[37].trim()),
            pending_request: p[38].into(),
            pending_color: p[39].trim().into(),
            ask_bg: p[40].trim().into(),
            limit: crate::model::Limit::parse(p[41], p[42]),
            harness: p[43].trim().into(),
            thread_at: num(p[44].trim()),
            stash_frozen: p[45].into(),
            stash_cold: p[46].into(),
            stash_wake: num(p[47].trim()),
            child: Some(p[48].trim()).filter(|c| is_window_id(c) && *c != p[2]).unwrap_or("").into(),
            kids: None,
            raw_child: p[48].into(),
            raw_parent: p[51].trim().into(),
            spawn_id: p[52].trim().into(),
            spawn_task: p[53].into(),
            spawn_result: p[54].trim().into(),
            kid_orphan: p[55].trim().into(),
            snooze_back: num(p[56].trim()).filter(|&t| t > 0),
            turn_start: num(p[58].trim()),
            // (Its ETR, `@agent_progress_eta`, and its seed mark,
            // `@agent_progress_seed`, ride on the report: none without one.)
            progress: crate::progress::Report::parse(p[57])
                .map(|r| if goal.is_empty() { r.with_eta(p[70]) } else { r.with_goal_eta(p[70]) }.with_seed(p[72])),
            goal,
            label: label.into(),
            session,
            raw,
            rec: agent_state::record::Record::default(),
        };
        Some(w)
    }

    pub fn is_parked(&self) -> bool {
        self.session == HOLD
    }

    /// A PENDING SPACE's claude: in the hidden [`PENDING`] session with
    /// `@pending_space` set. Going to it opens its popup (`space.sh
    /// pending-open`), never selects it; adoption clears the option and
    /// moves the window into its space, where it is an ordinary agent.
    pub fn is_pending(&self) -> bool {
        self.session == PENDING && self.pending_space.is_some()
    }

    /// The window has a dashboard pane ([`DASH_OPTION`]).
    pub fn has_dash(&self) -> bool {
        self.pane_list.iter().any(|p| p.dash)
    }

    /// The pane focus must move to when this window is selected: its
    /// lowest-indexed non-dashboard pane (the shell under the dashboard,
    /// as spaces.conf's `{down-of}`), but only while a DASHBOARD is the active pane
    /// (None otherwise: the active pane is already right, or there is no
    /// other pane).
    pub fn focus_pane(&self) -> Option<&str> {
        if !self.pane_list.iter().any(|p| p.dash && p.active) {
            return None;
        }
        self.pane_list.iter().find(|p| !p.dash).map(|p| p.id.as_str())
    }

    /// What a capture of "the window" targets: the window id (its active
    /// pane) unless it has a dashboard; then its active non-dashboard pane,
    /// else its lowest-indexed one (the window id when it has none).
    pub fn capture_target(&self) -> String {
        if !self.has_dash() {
            return self.id.clone();
        }
        let mut real = self.pane_list.iter().filter(|p| !p.dash);
        let first = real.clone().next();
        real.find(|p| p.active).or(first).map_or_else(|| self.id.clone(), |p| p.id.clone())
    }

    /// The watcher's `slot_pending_fresh`: `@agent_pending` is an epoch no
    /// older than [`SLOT_PENDING_TTL`] (whole seconds, as its `$(( now -
    /// pend ))`; a stamp from the future counts). [`crate::view::holds_slot`]
    /// pairs it with the RAW state, as the watcher's slot rule does. Not a
    /// status: what an idle window with a fresh gate SHOWS is the library's
    /// (`ask` seen / [A2] working).
    pub fn pending_fresh(&self, now: f64) -> bool {
        if !digits(&self.pending) {
            return false;
        }
        match self.pending.parse::<i64>() {
            Ok(t) => (now.floor() as i64).saturating_sub(t) <= SLOT_PENDING_TTL,
            Err(_) => false,
        }
    }
}

/// How long a fresh `@agent_pending` keeps an idle agent's SLOT, in seconds
/// (agent-tab-watcher.sh's slot rule uses the same 600).
pub const SLOT_PENDING_TTL: i64 = 600;

/// One `list-clients` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub tty: String,
    pub window_id: String,
    /// "" when a 4-field (old Python-format) row was parsed.
    pub session: String,
    /// The global `@spaces` and `@strip_scope` as this row printed them ("":
    /// unset, or a row of an older, shorter format).
    pub spaces: String,
    pub strip_scope: String,
    /// The client's session has `@space_hidden` "1" (spaces.conf marks the
    /// hidden sessions so).
    pub space_hidden: bool,
    /// The client process (`#{client_pid}`): the sidebar leaves when it exits.
    pub pid: Option<i32>,
    /// The key table and the global status options ([`STATUS_FORMATS`]).
    pub status: Status,
}

impl Client {
    /// agent-roster.py `parse_client_rows`, one row:
    /// `"" US client US tty US win [US session [US spaces US scope [US space_hidden [US pid]]]]`.
    pub fn parse(line: &str) -> Option<Client> {
        let p: Vec<&str> = line.split(US).collect();
        if matches!(p.len(), 4 | 5 | 7 | 8 | 9 | CLIENT_FIELDS) && p[0].is_empty() && p[1] == CLIENT_TAG {
            let f = |i: usize| restore(p.get(i).unwrap_or(&""));
            let pid = p.get(8).filter(|s| digits(s)).and_then(|s| s.parse::<i32>().ok()).filter(|&n| n > 0);
            let status = Status::from_fields(&|i| f(9 + i));
            Some(Client { tty: p[2].into(), window_id: p[3].into(), session: f(4), spaces: f(5), strip_scope: f(6),
                space_hidden: f(7) == "1", pid, status })
        } else {
            None
        }
    }
}

/// One refresh's worth of tmux state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// Every window row, in tmux's order (session by session, index order),
    /// but the master's.
    pub windows: Vec<Window>,
    pub clients: Vec<Client>,
    /// THE MASTER (`@agent_master`): taken out of [`windows`](Self::windows)
    /// once every window is derived, so no list, count, letter, slot, step or
    /// NEEDS YOU can ever hold it; only what means it by name looks here (its
    /// own sidebar row, [`Snapshot::find`]). None: not running, and in a
    /// snapshot not derived yet ([`Snapshot::parse_rows`]).
    pub master: Option<Window>,
}

impl Snapshot {
    /// Both row kinds out of one call's stdout (anything else is skipped),
    /// NOT yet derived: [`Snapshot::parse_live`], [`Snapshot::parse`] and
    /// [`Snapshot::parse_at`] each derive it once.
    pub fn parse_rows(text: &str) -> Snapshot {
        let mut s = Snapshot::default();
        for line in text.lines() {
            if let Some(w) = Window::parse_row(line) {
                s.windows.push(w);
            } else if let Some(c) = Client::parse(line) {
                s.clients.push(c);
            }
        }
        s
    }

    /// A LIVE snapshot: parsed, every window derived together, once, with
    /// the Claude session files and the pause files
    /// ([`crate::status::derive_live`]). What every refresh reads.
    pub fn parse_live(text: &str) -> Snapshot {
        Snapshot::parse_live_on(text, &Tmux::from_env().server_socket())
    }

    /// [`Snapshot::parse_live`] for the server at `socket` (its codex
    /// records only).
    pub fn parse_live_on(text: &str, socket: &std::path::Path) -> Snapshot {
        let mut s = Snapshot::parse_rows(text);
        crate::status::derive_live(&mut s.windows, socket);
        s.split_master();
        s
    }

    /// Parsed and derived together (families) WITHOUT the harness and pause
    /// files, at the real clock: fixtures and offline reads (never the live
    /// path: [`Snapshot::parse_live`]).
    pub fn parse(text: &str) -> Snapshot {
        Snapshot::parse_at(text, crate::status::now())
    }

    /// [`Snapshot::parse`] at `now` (epoch seconds): fixtures whose stamps
    /// are fixed.
    pub fn parse_at(text: &str, now: i64) -> Snapshot {
        let mut s = Snapshot::parse_rows(text);
        crate::status::derive(&mut s.windows, &[], &Default::default(), now);
        s.split_master();
        s
    }

    /// Move the master's window (every row of it: it may be linked) out of
    /// `windows`. After the derivation, never before: the library reads every
    /// window of the server together (families, the records' places).
    fn split_master(&mut self) {
        let (master, rest) = std::mem::take(&mut self.windows).into_iter().partition(|w| w.master);
        self.windows = rest;
        self.master = Vec::into_iter(master).next();
    }

    /// The client with this tty.
    pub fn client(&self, tty: &str) -> Option<&Client> {
        self.clients.iter().find(|c| c.tty == tty)
    }

    /// agent-roster.py `parse_clients(text).get(client)`: the window a client is on.
    pub fn client_window(&self, tty: &str) -> Option<&str> {
        self.client(tty).map(|c| c.window_id.as_str())
    }

    /// The pulse phase: @agent_blink is a global option, so the first row's
    /// value is everyone's (agent-roster.py `render`).
    pub fn blink(&self) -> bool {
        self.any_row().is_some_and(|w| w.blink == "1")
    }

    /// @agent_mru_cur and @agent_mru_prev (global options, so the first
    /// row's values are everyone's); "" = unset.
    pub fn mru(&self) -> (&str, &str) {
        self.any_row().map_or(("", ""), |w| (w.mru_cur.trim(), w.mru_prev.trim()))
    }

    /// A row to read the GLOBAL options off (every row carries them); the
    /// master's when it is the only window.
    fn any_row(&self) -> Option<&Window> {
        self.windows.first().or(self.master.as_ref())
    }

    /// Window `id`'s first row, the MASTER's included: for what a caller
    /// names by id, whoever it is (an answer, a diff).
    pub fn find(&self, id: &str) -> Option<&Window> {
        self.windows.iter().chain(&self.master).find(|w| w.id == id)
    }

    /// Every row of a window id (one per session it is linked into); none
    /// for the master ([`Snapshot::find`]).
    pub fn rows<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Window> + 'a {
        self.windows.iter().filter(move |w| w.id == id)
    }

    /// The row of `id` in `session`, if the window is (still) there.
    pub fn row_in(&self, id: &str, session: &str) -> Option<&Window> {
        self.windows.iter().find(|w| w.id == id && w.session == session)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A window row in the snapshot format (the Python tests' `line()`): a row with any FIELDS set by name; the rest default like the Python
    /// helper (name "zsh", blink "1", active "0", panes "1").
    pub fn row(session: &str, index: u32, id: &str, set: &[(&str, &str)]) -> String {
        let mut v: Vec<String> = FIELDS.iter().map(|_| String::new()).collect();
        v[0] = session.into();
        v[1] = index.to_string();
        v[2] = id.into();
        v[3] = "zsh".into();
        v[9] = "0".into();
        v[10] = "1".into();
        v[14] = "0".into();
        v[15] = "1".into();
        for (k, val) in set {
            let i = FIELDS.iter().position(|f| f == k).unwrap_or_else(|| panic!("no field {k}"));
            v[i] = val.to_string();
        }
        v.join(&US.to_string())
    }

    #[test]
    fn formats_line_up() {
        assert_eq!(FIELDS.len(), FORMATS.len());
        // The Python FMT is our first 20 fields, byte for byte (before guarding).
        let py = "#{session_name}\x1f#{window_index}\x1f#{window_id}\x1f#{window_name}\x1f#{@agent_state}\x1f#{@agent_summary}\x1f#{@agent_workflow}\x1f#{@agent_cua}\x1f#{@agent_since}\x1f#{session_last_attached}\x1f#{@agent_blink}\x1f#{@stash_label}\x1f#{@stash_session}\x1f#{@stash_ts}\x1f#{window_active}\x1f#{window_panes}\x1f#{pane_current_path}\x1f#{@agent_kind}\x1f#{@agent_detail_kind}\x1f#{@agent_detail}";
        assert!(FORMATS.join("\x1f").starts_with(py));
        assert_eq!(guarded("#{window_id}"), "#{window_id}");
        assert_eq!(guarded("#{@agent_summary}"), "#{s/\n/\u{E00A}/:#{s/\x1f/\u{E01F}/:@agent_summary}}");
        assert!(fmt().contains(&guarded("#{pane_current_path}")));
    }

    #[test]
    fn ctype_fix_only_when_needed() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        assert!(utf8_ctype_env(env(&[("LANG", "en_US.UTF-8")])).is_empty());
        assert!(utf8_ctype_env(env(&[("LC_CTYPE", "en_US.utf8"), ("LANG", "C")])).is_empty());
        assert_eq!(utf8_ctype_env(env(&[])), vec![("LC_CTYPE", Some("en_US.UTF-8".into()))]);
        assert_eq!(utf8_ctype_env(env(&[("LANG", "C"), ("LC_COLLATE", "C")])), vec![("LC_CTYPE", Some("en_US.UTF-8".into()))]);
        assert_eq!(
            utf8_ctype_env(env(&[("LC_ALL", "C"), ("LANG", "en_US.UTF-8")])),
            vec![("LC_ALL", None), ("LC_COLLATE", Some("C".into())), ("LC_NUMERIC", Some("C".into())),
                 ("LC_CTYPE", Some("en_US.UTF-8".into()))]
        );
        // An empty LC_ALL is unset, as setlocale sees it.
        assert!(utf8_ctype_env(env(&[("LC_ALL", ""), ("LANG", "en_US.UTF-8")])).is_empty());
    }

    /// `@agent_master` rides last; exactly "1" is the master.
    #[test]
    fn master_field() {
        let k = FIELDS.len() - 1;
        assert_eq!((FIELDS[k], FORMATS[k]), ("master", "#{@agent_master}"));
        for (v, want) in [("1", true), (" 1 ", true), ("", false), ("0", false), ("on", false)] {
            assert_eq!(Window::parse(&row("master", 1, "@9", &[("master", v)])).unwrap().master, want, "{v:?}");
        }
    }

    /// The master is no window of a derived snapshot: every row of it is
    /// apart (derived like the rest), and only [`Snapshot::find`] knows it.
    /// The global options are still read when it is the only window.
    #[test]
    fn the_master_is_kept_apart() {
        let m = |s: &str| row(s, 1, "@9", &[("master", "1"), ("state", "running"), ("mru_cur", "@1")]);
        let s = Snapshot::parse(&[row("main", 1, "@1", &[("state", "idle")]), m("master"), m("work")].join("\n"));
        assert_eq!(s.windows.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["@1"]);
        let w = s.master.as_ref().unwrap();
        assert_eq!((w.id.as_str(), w.session.as_str(), w.cat()), ("@9", "master", Some(crate::model::Cat::Working)));
        assert_eq!((s.rows("@9").count(), s.row_in("@9", "master")), (0, None));
        assert_eq!((s.find("@9").map(|w| w.id.as_str()), s.find("@1").map(|w| w.id.as_str()), s.find("@2")), (Some("@9"), Some("@1"), None));
        let alone = Snapshot::parse(&m("master"));
        assert!(alone.windows.is_empty() && alone.blink());
        assert_eq!(alone.mru(), ("@1", ""));
    }

    #[test]
    fn standins_are_restored() {
        let lf = LF_STANDIN.to_string();
        let us = US_STANDIN.to_string();
        let w = Window::parse(&row("main", 1, "@1", &[
            ("summary", &format!("a{lf}b{us}c")), ("path", &format!("/tmp/x{lf}y")),
            ("stash_label", &format!("p{lf}q")), ("detail", &format!("d{us}e")),
        ])).unwrap();
        assert_eq!((w.summary.as_str(), w.path.as_str()), ("a\nb\x1fc", "/tmp/x\ny"));
        assert_eq!((w.stash_label.as_str(), w.detail.as_str(), w.label.as_str()), ("p\nq", "d\x1fe", "a\nb\x1fc"));
        let c = Client::parse(&format!("\x1fclient\x1f/dev/x\x1f@1\x1fs{lf}t")).unwrap();
        assert_eq!(c.session, "s\nt");
    }

    #[test]
    fn parse_rows() {
        let text = [
            row("main", 1, "@1", &[("state", "idle"), ("summary", "proj/One"), ("since", "100 idle"),
                ("last_attached", "50"), ("active", "1"), ("panes", "2"), ("path", "/tmp/x"),
                ("kind", "claude"), ("detail_kind", "ask"), ("detail", "which?")]),
            row("main", 2, "@2", &[]),
            row("stash", 3, "@9", &[("summary", "stale/summary"), ("stash_label", "proj/Suspended"),
                ("stash_session", "abc-123"), ("stash_ts", "500"), ("stash_origin", "work")]),
            row("main", 4, "@10", &[("summary", "live/summary"), ("stash_label", "frozen/label")]),
            "\x1fclient\x1f/dev/ttys001\x1f@2\x1fmain".into(),
            "\x1fclient\x1f/dev/ttys002\x1f@1".into(),
        ]
        .join("\n");
        let s = Snapshot::parse(&text);
        assert_eq!(s.windows.len(), 4);
        let w = &s.windows[0];
        assert_eq!((w.index, w.since_t, w.last_attached, w.active, w.panes), (1, Some(100), 50, true, 2));
        assert_eq!((w.kind.as_str(), w.detail_kind.as_str(), w.detail.as_str()), ("claude", "ask", "which?"));
        assert_eq!(w.label, "proj/One");
        assert_eq!(s.windows[1].label, "zsh"); // name fallback
        assert_eq!(s.windows[2].label, "proj/Suspended"); // parked: the stash label wins
        assert_eq!(s.windows[2].stash_t, Some(500));
        assert_eq!(s.windows[2].stash_origin, "work");
        assert_eq!(s.windows[3].label, "live/summary"); // left the stash: label ignored
        assert_eq!(s.clients.len(), 2);
        assert_eq!(s.client_window("/dev/ttys001"), Some("@2"));
        assert_eq!(s.client("/dev/ttys001").unwrap().session, "main");
        assert_eq!(s.client("/dev/ttys002").unwrap().session, "");
        assert!(s.blink());
    }

    /// `@agent_progress` and `@agent_turn_start` ride in the window row; a
    /// report with another turn stamp still stands (only the indicator's
    /// unset ends it); a malformed one is none.
    #[test]
    fn progress_rides_in_the_row() {
        assert_eq!(FORMATS[FIELDS.iter().position(|f| *f == "progress").unwrap()], "#{@agent_progress}");
        assert_eq!(FORMATS[FIELDS.iter().position(|f| *f == "turn_start").unwrap()], "#{@agent_turn_start}");
        assert!(fmt().ends_with(&progress_tail()));
        let w = |p: &str, ts: &str| Window::parse(&row("main", 1, "@1", &[("progress", p), ("turn_start", ts)])).unwrap();
        let x = w("42 1000 900 - running tests", "900");
        assert_eq!(x.turn_start, Some(900));
        let r = x.progress.unwrap();
        assert_eq!((r.pct, r.at, r.until, r.label.as_str()), (42, 1000, None, "running tests"));
        assert_eq!(w("42 1000 800 - old stamp", "900").progress.map(|r| (r.pct, r.turn_start)), Some((42, 800)));
        assert_eq!(w("not a report", "900").progress, None);
        assert_eq!((w("", "").progress, w("", "").turn_start), (None, None));
        // A label with a newline (guarded through its stand-in) is one line.
        let lf = LF_STANDIN.to_string();
        assert_eq!(w(&format!("5 1000 0 - a{lf}b"), "").progress.unwrap().label, "a b");
        // Its ETR's deadline, `@agent_progress_eta`, rides last and on the
        // report: none without a report.
        assert_eq!((FIELDS[FIELDS.len() - 11], FORMATS[FIELDS.len() - 11]), ("progress_eta", "#{@agent_progress_eta}"));
        let e = |p: &str, eta: &str| Window::parse(&row("main", 1, "@1", &[("progress", p), ("progress_eta", eta)])).unwrap().progress;
        assert_eq!(e("42 1000 900 - x", " 1720 ").and_then(|r| r.eta), Some(1720));
        assert_eq!(e("42 1000 900 - x", "").and_then(|r| r.eta), None);
        assert_eq!(e("", "1720"), None);
        // Its seed mark, `@agent_progress_seed`, rides last but one (before
        // `@agent_settle`) and on the report too: `1` a seed; anything else
        // (unset) a real report.
        assert_eq!((FIELDS[FIELDS.len() - 9], FORMATS[FIELDS.len() - 9]), ("progress_seed", "#{@agent_progress_seed}"));
        let s = |p: &str, seed: &str| Window::parse(&row("main", 1, "@1", &[("progress", p), ("progress_seed", seed)])).unwrap().progress;
        assert_eq!(s("0 1000 900 -", "1").map(|r| r.seed), Some(true));
        assert_eq!(s("0 1000 900 -", " 1 ").map(|r| r.seed), Some(true));
        for not in ["", "0", "yes"] {
            assert_eq!(s("0 1000 900 -", not).map(|r| r.seed), Some(false), "{not:?}");
        }
        assert_eq!(s("", "1"), None);
    }

    #[test]
    fn client_rows_carry_the_scope_options() {
        // (A guarded format holds a US itself, so compare it whole.)
        let want = ["", CLIENT_TAG, "#{client_tty}", "#{window_id}", &guarded("#{session_name}"), &guarded("#{@spaces}"),
            &guarded("#{@strip_scope}"), &guarded("#{@space_hidden}"), "#{client_pid}"].join("\x1f");
        let tail: Vec<String> = STATUS_FORMATS.iter().map(|f| guarded(f)).collect();
        assert_eq!(client_fmt(), format!("{want}\x1f{}", tail.join("\x1f")));
        // A full row: the key table and the status options, in order.
        let mut full: Vec<String> = ["", "client", "/dev/g", "@9", "main", "on", "", "", "77"].map(String::from).to_vec();
        full.extend((0..STATUS_FORMATS.len()).map(|i| format!("v{i}")));
        let c = Client::parse(&full.join("\x1f")).unwrap();
        assert_eq!((c.pid, c.status.key_table.as_str(), c.status.sidebar_open.as_str(), c.status.provider_label.as_str()),
            (Some(77), "v0", "v1", "v12"));
        assert_eq!(c.status.status_line, "v13");
        // The meters' numbers: five per window, session then weekly then scoped.
        assert_eq!(c.status.meters[0], Meter { used: "v14".into(), expected: "v15".into(), delta: "v16".into(),
            resets: "v17".into(), members: "v18".into() });
        assert_eq!((c.status.meters[1].used.as_str(), c.status.meters[2].members.as_str()), ("v19", "v28"));
        assert_eq!((c.status.toast.as_str(), c.status.sidebar_clients.as_str()), ("v29", "v30"));
        assert_eq!((c.status.sidebar_width.as_str(), c.status.server_start.as_str()), ("v31", "v32"));
        assert_eq!(c.status.stale_after, "v33");
        assert_eq!(c.status.limit_autoresume, "v34");
        assert_eq!(c.status.session_limit, "v35");
        // No session window only for "0" (trimmed); "1" and unknown "" keep it.
        for (raw, none) in [("0", true), (" 0 ", true), ("1", false), ("", false), ("junk", false)] {
            assert_eq!(Status { session_limit: raw.into(), ..Status::default() }.no_session_limit(), none, "{raw:?}");
        }
        // Auto-resume: on unless off / 0 / false / no (trimmed, any case),
        // as agent-pause.py reads it.
        for (raw, on) in [("", true), ("on", true), ("1", true), ("yes", true), ("junk", true), ("off", false),
            (" off ", false), ("OFF", false), ("0", false), ("false", false), ("False", false), (" no", false), ("NO", false)] {
            assert_eq!(Status { limit_autoresume: raw.into(), ..Status::default() }.limit_autoresume(), on, "{raw:?}");
        }
        // One field short or long: not a client row.
        assert!(Client::parse(&full[..full.len() - 1].join("\x1f")).is_none());
        let s = Snapshot::parse(&[
            "\x1fclient\x1f/dev/a\x1f@3\x1fmain\x1fon\x1fall\x1f\x1f4242",
            "\x1fclient\x1f/dev/b\x1f@4\x1fwork",
            "\x1fclient\x1f/dev/c\x1f@5",
            "\x1fclient\x1f/dev/d\x1f@6\x1fmain\x1fon", // 6 fields: no format ever printed that
            "\x1fclient\x1f/dev/e\x1f@7\x1fscratch\x1fon\x1f\x1f1",
            "\x1fclient\x1f/dev/f\x1f@8\x1fmain\x1fon\x1fall", // agent-roster.py's 7-field row
        ]
        .join("\n"));
        let got: Vec<_> = s.clients.iter()
            .map(|c| (c.tty.as_str(), c.session.as_str(), c.spaces.as_str(), c.strip_scope.as_str(), c.space_hidden))
            .collect();
        assert_eq!(got, [("/dev/a", "main", "on", "all", false), ("/dev/b", "work", "", "", false),
            ("/dev/c", "", "", "", false), ("/dev/e", "scratch", "on", "", true), ("/dev/f", "main", "on", "all", false)]);
        let pids: Vec<_> = s.clients.iter().map(|c| c.pid).collect();
        assert_eq!(pids, [Some(4242), None, None, None, None]);
    }

    #[test]
    fn empty_fields_and_garbage() {
        // Every field empty: still a row, with the Python's defaults.
        let empty = vec![""; FIELDS.len()].join("\x1f");
        let w = Window::parse(&empty).unwrap();
        assert_eq!((w.index, w.panes, w.since_t, w.last_attached, w.active, w.slot), (0, 1, None, 0, false, None));
        // The rows of an older format are not rows.
        assert!(Window::parse(&vec![""; 21].join("\x1f")).is_none());
        assert!(Window::parse(&vec![""; 22].join("\x1f")).is_none());
        assert!(Window::parse(&vec![""; 23].join("\x1f")).is_none());
        assert!(Window::parse(&vec![""; 25].join("\x1f")).is_none());
        assert!(Window::parse(&vec![""; 26].join("\x1f")).is_none());
        assert!(Window::parse(&vec![""; 27].join("\x1f")).is_none());
        assert!(Window::parse(&vec![""; 29].join("\x1f")).is_none());
        assert!(Window::parse(&vec![""; 30].join("\x1f")).is_none());
        assert!(Window::parse(&vec![""; 31].join("\x1f")).is_none());
        assert_eq!(w.label, "");
        // A fresh @agent_pending (the watcher's slot rule): an epoch at most
        // 600 s old.
        let now = 1_700_000_000.0;
        let ans = |_st: &str, p: &str, now: f64| Window::parse(&row("s", 1, "@1", &[("pending", p)])).unwrap().pending_fresh(now);
        assert!(ans("idle", "1700000000", now)); // 0 s
        assert!(ans("idle", "1699999400", now)); // 600 s: holds
        assert!(!ans("idle", "1699999399", now)); // 601 s: lapsed
        assert!(ans("idle", "1699999400", now + 0.9)); // whole seconds, as the watcher's $(( ))
        assert!(ans("idle", "1700000100", now)); // from the future: fresh
        // Junk or empty is never answered; other states never are.
        for junk in ["", "x", "1700000000x", " 1700000000", "-5", "1.5", "99999999999999999999"] {
            assert!(!ans("idle", junk, now), "{junk:?}");
        }
        // Non-numeric numbers.
        let w = Window::parse(&row("s", 0, "@1", &[("index", "x1"), ("panes", "-2"), ("since", "abc 5"),
            ("last_attached", "1.5"), ("stash_ts", "12a")])).unwrap();
        assert_eq!((w.index, w.panes, w.since_t, w.last_attached, w.stash_t), (0, 1, None, 0, None));
        // " 150 x": the library's reading (the first whitespace word): 150.
        let w = Window::parse(&row("s", 0, "@1", &[("since", " 150 x")])).unwrap();
        assert_eq!(w.since_t, Some(150));
        // Wrong field counts, a stray US in a summary, junk lines.
        let mut bad = row("s", 1, "@1", &[]);
        bad.push('\x1f');
        let text = format!("{bad}\nhello\n\n\x1f\x1f\x1f\n\x1fclient\x1f/dev/x\n\x1fnotclient\x1f/dev/x\x1f@1\n{}",
            row("s", 1, "@1", &[("summary", "a\x1fb")]));
        let s = Snapshot::parse(&text);
        assert!(s.windows.is_empty(), "{:?}", s.windows);
        assert!(s.clients.is_empty());
        assert!(!s.blink());
        // Non-UTF-8 never gets here (decoded lossily), but odd text is fine.
        let w = Window::parse(&row("日本", 2, "@3", &[("summary", "🫠 x\tz")])).unwrap();
        assert_eq!((w.session.as_str(), w.label.as_str()), ("日本", "🫠 x\tz"));
    }

    /// A row from an older format (79 fields, before `goal`; 75, before `progress_hooked`; 71, before `progress_seed`; 70, before `turn_next`; 69, before `progress_eta`; 57,
    /// before `progress` and
    /// `turn_start`; 56, before `snooze_back`; 53,
    /// before `spawn_task`,
    /// `spawn_result` and `kid_orphan`; 51, before `parent` and `spawn_id`;
    /// 59, before the status library's own options (`start_time`,
    /// `@agent_turn_end` ...); 48, before the kids' options; 47,
    /// before `stash_wake`; 45, before `stash_frozen` and `stash_cold`; 44,
    /// before `thread_at`; 43, before `harness`; 41, before `limit` and
    /// `limit_lifted`; 40, before `ask_bg`; 37, before the pending space's
    /// options; 34, before `pinned`, `session_id` and `pin_key`) or one with
    /// a field too many is no window: never misread by position.
    #[test]
    fn rows_of_the_wrong_length_are_rejected() {
        assert_eq!(FIELDS.len(), 81);
        for n in [34, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 82] {
            assert!(Window::parse(&vec!["x"; n].join("\x1f")).is_none(), "{n}");
        }
        assert!(Window::parse(&vec!["x"; 81].join("\x1f")).is_some());
        assert_ne!(FIELDS.len(), CLIENT_FIELDS);
    }

    /// `@stash_wake` rides after the stash's other options and before the
    /// kids' (no extra tmux call), guarded; digits only (trimmed), else None.
    #[test]
    fn stash_wake_field() {
        assert_eq!((FIELDS[47], FORMATS[47]), ("stash_wake", "#{@stash_wake}"));
        assert!(fmt().contains(&format!("\x1f{}\x1f", guarded("#{@stash_wake}"))));
        assert!(fmt().contains(&format!("\x1f{}\x1f", guarded("#{@agent_kid_orphan}"))));
        let at = |v: &str| Window::parse(&row("stash", 1, "@1", &[("stash_wake", v)])).unwrap().stash_wake;
        assert_eq!(at(" 1792400000 "), Some(1_792_400_000));
        assert_eq!((at(""), at("soon"), at("-5")), (None, None, None));
    }

    /// `@stash_frozen` and `@stash_cold` ride in the same one format
    /// (no extra tmux call), guarded like the other user options (a frozen
    /// argv is free text), read raw; unset is "".
    #[test]
    fn stash_freeze_fields_are_last() {
        assert_eq!((FIELDS[45], FORMATS[45]), ("stash_frozen", "#{@stash_frozen}"));
        assert_eq!((FIELDS[46], FORMATS[46]), ("stash_cold", "#{@stash_cold}"));
        assert!(fmt().contains(&format!("{}\x1f{}", guarded("#{@stash_frozen}"), guarded("#{@stash_cold}"))));
        let argv = "0\x1f4242\x1fpython3 -m http.server\x1f/tmp/x";
        let w = Window::parse(&row("stash", 1, "@1", &[("stash_frozen", &argv.replace('\x1f', &US_STANDIN.to_string())),
            ("stash_cold", "1")])).unwrap();
        assert_eq!((w.stash_frozen.as_str(), w.stash_cold.as_str()), (argv, "1"));
        let w = Window::parse(&row("stash", 1, "@1", &[])).unwrap();
        assert_eq!((w.stash_frozen.as_str(), w.stash_cold.as_str()), ("", ""));
    }

    /// `@thread_at` rides in the same one format (no extra tmux call),
    /// guarded like the other user options; digits only (trimmed), else
    /// None (unset, junk: the sidebar reads that as fresh).
    #[test]
    fn thread_at_field() {
        assert_eq!((FIELDS[44], FORMATS[44]), ("thread_at", "#{@thread_at}"));
        assert!(fmt().contains(&guarded("#{@thread_at}")));
        let at = |v: &str| Window::parse(&row("main", 1, "@1", &[("state", "idle"), ("thread_at", v)])).unwrap().thread_at;
        assert_eq!(at(" 1792400000 "), Some(1_792_400_000));
        assert_eq!((at(""), at("soon"), at("-5")), (None, None, None));
    }

    /// `@snooze_back` rides LAST, after the kids' options (no extra tmux
    /// call), guarded like the other user options; a positive integer
    /// (trimmed), else None: unset, junk, a sign, `0` (the sidebar draws no
    /// mark).
    #[test]
    fn snooze_back_field() {
        assert_eq!((FIELDS[56], FORMATS[56]), ("snooze_back", "#{@snooze_back}"));
        assert!(head().ends_with(&format!("\x1f{}", guarded("#{@snooze_back}"))));
        let at = |v: &str| Window::parse(&row("main", 1, "@1", &[("snooze_back", v)])).unwrap().snooze_back;
        assert_eq!(at(" 1792400000 "), Some(1_792_400_000));
        assert_eq!(at("1"), Some(1));
        for junk in ["", "0", "00", "-5", "+5", "soon", "1.5", "17924 00000", "99999999999999999999"] {
            assert_eq!(at(junk), None, "{junk:?}");
        }
        // On a shell (no agent state) as on an agent.
        let w = Window::parse(&row("main", 2, "@2", &[("state", ""), ("snooze_back", "1792400000")])).unwrap();
        assert_eq!((w.state.as_str(), w.snooze_back), ("", Some(1_792_400_000)));
    }

    /// `@agent_goal` rides last of all (no extra tmux call), guarded, read as
    /// one scrubbed line; with one, the ETR's deadline may be past already
    /// when the report is stamped.
    #[test]
    fn goal_field() {
        assert_eq!((FIELDS[79], FORMATS[79]), ("goal", "#{@agent_goal}"));
        let w = |g: &str, eta: &str| Window::parse(&row("main", 1, "@1", &[("state", "running"), ("goal", g),
            ("progress", "40 10000 0 - x"), ("progress_eta", eta)])).unwrap();
        assert_eq!(w("build 26 on the phone", "").goal, "build 26 on the phone");
        assert_eq!(w(&format!(" a\x1b[31m{LF_STANDIN}\tb\u{9b} "), "").goal, "a [31m b");
        let eta = |g: &str, e: &str| w(g, e).progress.unwrap().eta;
        assert_eq!((eta("build 26", "9820"), eta("", "9820"), eta(" \t", "9820")), (Some(9820), None, None));
        assert_eq!((eta("build 26", "10600"), eta("", "10600")), (Some(10600), Some(10600)));
    }

    /// `@tab_busy` and `@agent_born` ride last of all (no extra tmux call),
    /// guarded, on a shell as on an agent.
    #[test]
    fn busy_and_born_fields() {
        assert_eq!((FIELDS[76], FORMATS[76]), ("tab_busy", "#{@tab_busy}"));
        assert_eq!((FIELDS[77], FORMATS[77]), ("born", "#{@agent_born}"));
        assert!(fmt().ends_with(&format!("\x1f{}\x1f{}\x1f{}\x1f{}", guarded("#{@agent_born}"), guarded("#{@agent_ask_open}"), guarded("#{@agent_goal}"), guarded("#{@agent_master}"))));
        let w = Window::parse(&row("main", 1, "@1", &[("tab_busy", "parking 1792400000"), ("born", " 1792400001 ")])).unwrap();
        assert_eq!(w.tab_busy, Some(crate::view::Busy { verb: crate::view::Verb::Parking, at: 1_792_400_000 }));
        assert_eq!(w.born, Some(1_792_400_001));
        let w = Window::parse(&row("main", 1, "@1", &[])).unwrap();
        assert_eq!((w.tab_busy, w.born), (None, None));
    }

    /// `@space_fold_hours` rides the client row's status tail (field 36;
    /// ⌘E's `@launch_agents` no longer rides it: the launcher popup,
    /// `agent-ui launch`, reads it in its own one call).
    #[test]
    fn fold_hours_field() {
        assert_eq!(STATUS_FORMATS[36], "#{@space_fold_hours}");
        assert!(!STATUS_FORMATS.contains(&"#{@launch_agents}"));
        let mut f: Vec<String> = ["", CLIENT_TAG, "/dev/x", "@1", "main", "on", "", "", "1"].map(String::from).to_vec();
        f.extend((0..STATUS_FORMATS.len()).map(|i| if i == 36 { "6".into() } else { String::new() }));
        let c = Client::parse(&f.join("\x1f")).unwrap();
        assert_eq!(c.status.fold_hours, "6");
    }

    /// `@agent_kept` rides last but one in the window row (guarded, before
    /// `@agent_progress_eta`): unset is None,
    /// digits the keep time, anything else still kept (0); `@kept_ask_days`
    /// rides last in the client row.
    #[test]
    fn kept_fields() {
        assert_eq!((FORMATS[FIELDS.len() - 13], FORMATS[FIELDS.len() - 12]), ("#{@agent_kept}", "#{@agent_kept_asked}"));
        let a = |v: &str| Window::parse(&row("main", 1, "@1", &[("kept_asked", v)])).unwrap().kept_asked;
        assert_eq!((a(""), a("77"), a("x")), (None, Some(77), None));
        let w = |v: &str| Window::parse(&row("main", 1, "@1", &[("kept", v)])).unwrap().kept;
        assert_eq!((w(""), w("1792418628"), w(" 12 "), w("yes")), (None, Some(1_792_418_628), Some(12), Some(0)));
        // `@agent_settle` rides before `pane_cmds`, trimmed; then, last of
        // all, `@agent_progress_hooked`: true only as "<epoch> <the window's
        // @agent_session_id>".
        assert_eq!(FORMATS[FIELDS.len() - 8], "#{@agent_settle}");
        assert_eq!((FIELDS[FIELDS.len() - 7], FORMATS[FIELDS.len() - 7]), ("pane_cmds", agent_state::tmux::PANE_CMDS));
        assert_eq!((FIELDS[FIELDS.len() - 6], FORMATS[FIELDS.len() - 6]), ("progress_hooked", "#{@agent_progress_hooked}"));
        let h = |v: &str, sid: &str| {
            Window::parse(&row("main", 1, "@1", &[("progress_hooked", v), ("session_id", sid)])).unwrap().progress_hooked
        };
        assert!(h("1792418628 01a2-x", "01a2-x") && h(" 1792418628  01a2-x ", " 01a2-x "));
        // Another session's mark (a dead Codex's, a subagent's), the old
        // epoch-only format, no session, junk: none.
        for (v, sid) in [("1792418628 01a2-x", "01a2-y"), ("1792418628", "01a2-x"), ("1792418628 01a2-x", ""), ("", ""),
            ("", "01a2-x"), ("x 01a2-x", "01a2-x"), ("1792418628 01a2-x more", "01a2-x")] {
            assert!(!h(v, sid), "{v:?} {sid:?}");
        }
        let s = |v: &str| Window::parse(&row("main", 1, "@1", &[("settle", v)])).unwrap().settle;
        assert_eq!((s("").as_str(), s(" park ").as_str()), ("", "park"));
        assert_eq!(STATUS_FORMATS[41], "#{@kept_ask_days}");
        let mut f: Vec<String> = ["", CLIENT_TAG, "/dev/x", "@1", "main", "on", "", "", "1"].map(String::from).to_vec();
        f.extend((0..STATUS_FORMATS.len()).map(|i| if i == 41 { "5".into() } else { String::new() }));
        assert_eq!(Client::parse(&f.join("\x1f")).unwrap().status.kept_ask_days, "5");
    }

    /// `@sidebar_view` rides the status tail's last field (40), guarded like
    /// any user option; an older, shorter row reads as unset.
    #[test]
    fn sidebar_view_field() {
        assert_eq!(STATUS_FORMATS[40], "#{@sidebar_view}");
        let mut f: Vec<String> = ["", CLIENT_TAG, "/dev/x", "@1", "main", "on", "", "", "1"].map(String::from).to_vec();
        f.extend((0..STATUS_FORMATS.len()).map(|i| if i == 40 { "inbox".into() } else { String::new() }));
        assert_eq!(Client::parse(&f.join("\x1f")).unwrap().status.sidebar_view, "inbox");
        let old = Client::parse("\x1fclient\x1f/dev/x\x1f@1\x1fmain\x1fon\x1fall").unwrap();
        assert_eq!(old.status.sidebar_view, "");
    }

    /// OpenAI Codex's usage rides last in the client row (44..52), guarded:
    /// its two meters' used / expected / resets, then `@oai_stale` and
    /// `@oai_show`.
    #[test]
    fn oai_fields() {
        assert_eq!(&STATUS_FORMATS[44..], ["#{@oai_session_used}", "#{@oai_session_expected}", "#{@oai_session_resets}",
            "#{@oai_weekly_used}", "#{@oai_weekly_expected}", "#{@oai_weekly_resets}", "#{@oai_stale}", "#{@oai_show}"]);
        assert!(client_fmt().ends_with(&guarded("#{@oai_show}")));
        let mut f: Vec<String> = ["", CLIENT_TAG, "/dev/x", "@1", "main", "on", "", "", "1"].map(String::from).to_vec();
        f.extend((0..STATUS_FORMATS.len()).map(|i| match i {
            44 => "12".into(), 45 => "9".into(), 46 => "1800000000".into(),
            47 => "40".into(), 48 => "".into(), 49 => "1800500000".into(),
            50 => "0".into(), 51 => " 1 ".into(),
            _ => String::new(),
        }));
        let st = Client::parse(&f.join("\x1f")).unwrap().status;
        assert_eq!((st.oai[0].used.as_str(), st.oai[0].expected.as_str(), st.oai[0].resets.as_str()), ("12", "9", "1800000000"));
        assert_eq!((st.oai[1].used.as_str(), st.oai[1].expected.as_str(), st.oai[1].resets.as_str()), ("40", "", "1800500000"));
        assert_eq!((st.oai_stale.as_str(), st.oai_shown()), ("0", true));
        // An older row (none of them): nothing shown.
        let st = Client::parse("\x1fclient\x1f/dev/x\x1f@1\x1fmain\x1f\x1f\x1f\x1f1").unwrap().status;
        assert!(!st.oai_shown() && st.oai[0].used.is_empty());
    }

    /// The width mode's two fields (37, 38), then the full width the hop
    /// pre-size reads (39): the client's current
    /// window's pin, guarded like any user option, and the wide flag, a
    /// `#{P:…}` loop left unguarded (it prints only `1`s, and a loop inside
    /// the guard's `s/` modifiers would not parse).
    #[test]
    fn mode_fields() {
        assert_eq!((STATUS_FORMATS[37], STATUS_FORMATS[38]), ("#{@sidebar_mode_pin}", WIDE_FORMAT));
        assert_eq!((STATUS_FORMATS[39], STATUS_FORMATS.len()), ("#{@sidebar_cols_full}", 52));
        assert_eq!(guarded(WIDE_FORMAT), WIDE_FORMAT);
        assert!(client_fmt().contains(&format!("{}\x1f{WIDE_FORMAT}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f", guarded("#{@sidebar_mode_pin}"),
            guarded("#{@sidebar_cols_full}"), guarded("#{@sidebar_view}"), guarded("#{@kept_ask_days}"),
            guarded("#{@sidebar_cols_compact}"), guarded("#{@sidebar_cols_rail}"))));
        let parse = |pin: &str, wide: &str| {
            let mut f: Vec<String> = ["", CLIENT_TAG, "/dev/x", "@1", "main", "on", "", "", "1"].map(String::from).to_vec();
            f.extend((0..STATUS_FORMATS.len()).map(|i| match i {
                37 => pin.to_string(),
                38 => wide.to_string(),
                39 => "44".to_string(),
                42 => "24".to_string(),
                43 => "4".to_string(),
                _ => String::new(),
            }));
            Client::parse(&f.join("\x1f")).unwrap().status
        };
        let st = parse("rail", "1");
        assert_eq!((st.mode_pin, st.wide, st.mode()), (Some(Mode::Rail), true, Mode::Rail));
        assert_eq!((st.sidebar_cols_full.as_str(), st.sidebar_cols_compact.as_str(), st.sidebar_cols_rail.as_str()), ("44", "24", "4"));
        let st = parse("", "11");
        assert_eq!((st.mode_pin, st.wide, st.mode()), (None, true, Mode::Compact));
        let st = parse("bogus", "");
        assert_eq!((st.mode_pin, st.wide, st.mode()), (None, false, Mode::Full));
        assert_eq!(parse(" full ", "1").mode(), Mode::Full);
        // An older, 9-field row: no pin, not wide.
        let st = Client::parse("\x1fclient\x1f/dev/x\x1f@1\x1fmain\x1f\x1f\x1f\x1f1").unwrap().status;
        assert_eq!((st.mode_pin, st.wide), (None, false));
    }

    /// `@agent_harness` rides last in the same one format as `@agent_kind`
    /// (no extra tmux call), guarded like the other user options, read
    /// trimmed; unset is "".
    #[test]
    fn harness_field() {
        assert_eq!((FIELDS[43], FORMATS[43]), ("harness", "#{@agent_harness}"));
        assert!(fmt().contains(&guarded("#{@agent_harness}")));
        let w = Window::parse(&row("main", 1, "@1", &[("kind", "claude"), ("harness", " abby ")])).unwrap();
        assert_eq!((w.kind.as_str(), w.harness.as_str()), ("claude", "abby"));
        let w = Window::parse(&row("main", 1, "@1", &[("kind", "codex")])).unwrap();
        assert_eq!(w.harness, "");
    }

    /// The format's eight fields before `@snooze_back` (the last): the kids' options, then the raw link
    /// and agent-spawn's id (the letter filter's), then the kid rows' task,
    /// result and orphan tag, guarded.
    /// The row's last fields, `@agent_progress` and `@agent_turn_start`
    /// (after a US), each guarded.
    /// The progress fields, then the status library's own (`start_time`
    /// plain, the rest guarded), last.
    fn progress_tail() -> String {
        let status = ["#{start_time}", "#{@agent_turn_end}", "#{@agent_turn_result}", "#{@agent_turn_origin}",
            "#{@agent_bg_owner}", "#{@agent_kids_hold}", "#{@agent_kid_since}", "#{@agent_seen_at}", "#{@agent_asleep}", "#{@agent_kept}", "#{@agent_kept_asked}",
            "#{@agent_progress_eta}", "#{@agent_turn_next}", "#{@agent_progress_seed}", "#{@agent_settle}",
            agent_state::tmux::PANE_CMDS, "#{@agent_progress_hooked}", "#{@tab_busy}", "#{@agent_born}", "#{@agent_ask_open}", "#{@agent_goal}", "#{@agent_master}"]
            .map(guarded)
            .join("\x1f");
        format!("\x1f{}\x1f{}\x1f{status}", guarded("#{@agent_progress}"), guarded("#{@agent_turn_start}"))
    }

    fn kids_tail() -> String {
        ["#{@agent_child}", "#{@agent_ask_from}", "#{@agent_pause_voided}", "#{@agent_parent}", "#{@agent_spawn_id}",
            "#{@agent_spawn_task}", "#{@agent_spawn_result}", "#{@agent_kid_orphan}"]
            .map(guarded)
            .join("\x1f")
    }

    /// The row format without [`progress_tail`]: what the older fields'
    /// tests read the end of.
    #[allow(dead_code)]
    fn head() -> String {
        fmt().strip_suffix(&progress_tail()).expect("the progress fields are last").to_string()
    }

    /// The kids' options ride last, guarded; `@agent_child` is read only as
    /// another window's id (the fold). The kid COUNTS are the library's
    /// (`@agent_kids` / `@agent_kids_ask` are no longer read: their slots
    /// carry `@agent_ask_from` / `@agent_pause_voided`).
    #[test]
    fn kids_fields() {
        assert_eq!(&FIELDS[48..56], ["child", "ask_from", "pause_voided", "parent", "spawn_id", "spawn_task", "spawn_result", "kid_orphan"]);
        assert_eq!(&FORMATS[48..56], ["#{@agent_child}", "#{@agent_ask_from}", "#{@agent_pause_voided}", "#{@agent_parent}",
            "#{@agent_spawn_id}", "#{@agent_spawn_task}", "#{@agent_spawn_result}", "#{@agent_kid_orphan}"]);
        let kid = Window::parse(&row("main", 2, "@2", &[("spawn_task", "Parser rewrite"), ("spawn_result", " ready "),
            ("kid_orphan", " a ")])).unwrap();
        assert_eq!((kid.spawn_task.as_str(), kid.spawn_result.as_str(), kid.kid_orphan.as_str()), ("Parser rewrite", "ready", "a"));
        let none = Window::parse(&row("main", 2, "@2", &[])).unwrap();
        assert_eq!((none.spawn_task.as_str(), none.spawn_result.as_str(), none.kid_orphan.as_str()), ("", "", ""));
        let link = Window::parse(&row("main", 1, "@1", &[("parent", " @7 "), ("spawn_id", "s-ab1")])).unwrap();
        assert_eq!((link.raw_parent.as_str(), link.spawn_id.as_str(), link.child.as_str()), ("@7", "s-ab1", ""));
        let w = |set: &[(&str, &str)]| Window::parse(&row("main", 1, "@1", set)).unwrap();
        assert_eq!(w(&[("child", " @7 ")]).child, "@7");
        for junk in ["", "7", "@", "@x", "@1", "%3", "@7 @8"] {
            assert_eq!(w(&[("child", junk)]).child, "", "{junk:?}");
        }
        // A window alone has no kids, whatever it says.
        let plain = w(&[("state", "running")]);
        assert_eq!((plain.child.as_str(), plain.kids), ("", None));
    }

    /// `@agent_ask_bg` rides after the pending space's options, guarded like
    /// the other user options, and is read trimmed.
    #[test]
    fn ask_bg_field() {
        assert_eq!((FIELDS[40], FORMATS[40]), ("ask_bg", "#{@agent_ask_bg}"));
        let w = Window::parse(&row("main", 1, "@1", &[("state", "needs-input"), ("ask_bg", " 1 ")])).unwrap();
        assert_eq!(w.ask_bg, "1");
        let w = Window::parse(&row("main", 1, "@1", &[("state", "needs-input")])).unwrap();
        assert_eq!(w.ask_bg, "");
    }

    /// `@agent_limit` and `@agent_limit_lifted` ride last but the harness, guarded, and
    /// parse into the window's [`crate::model::Limit`]: unset is none; the
    /// reset, type and since words; a junk reset reads 0 (unknown); a lifted
    /// stamp that is not digits still lifts.
    #[test]
    fn the_limit_fields_are_last() {
        use crate::model::Limit;
        assert_eq!((FIELDS[41], FORMATS[41]), ("limit", "#{@agent_limit}"));
        assert_eq!((FIELDS[42], FORMATS[42]), ("limit_lifted", "#{@agent_limit_lifted}"));
        let lim = |l: &str, lifted: &str| Window::parse(&row("main", 1, "@1", &[("limit", l), ("limit_lifted", lifted)])).unwrap().limit;
        assert_eq!(lim("", ""), None);
        assert_eq!(lim("", "1792418628"), None); // lifted alone is no limit
        assert_eq!(lim("1792420000 seven_day 1792410000", ""),
            Some(Limit { resets_at: 1_792_420_000, garbled: false, kind: "seven_day".into(), since: Some(1_792_410_000), lifted: None }));
        assert_eq!(lim(" 0 model 5 ", " 9 "),
            Some(Limit { resets_at: 0, garbled: false, kind: "model".into(), since: Some(5), lifted: Some(9) }));
        assert_eq!(lim("soon", "yes"), Some(Limit { resets_at: 0, garbled: true, kind: "".into(), since: None, lifted: Some(0) }));
        assert!(head().ends_with(&format!("{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{KIDS_TAIL}\x1f{BACK}", guarded("#{@agent_limit}"),
            guarded("#{@agent_limit_lifted}"), guarded("#{@agent_harness}"), guarded("#{@thread_at}"),
            guarded("#{@stash_frozen}"), guarded("#{@stash_cold}"), guarded("#{@stash_wake}"),
            KIDS_TAIL = kids_tail(), BACK = guarded("#{@snooze_back}"))));
    }

    /// A pending space's options: only a window of the `pending` session
    /// with a valid `@pending_space` is one; the request is kept raw (a
    /// newline in it survives the row), the colour trimmed.
    #[test]
    fn pending_space_options() {
        let set = [("pending_space", "4"), ("pending_request", "make a\nrust cli"), ("pending_color", " #f5c2e7 ")];
        let w = Window::parse(&row(PENDING, 1, "@7", &set)).unwrap();
        assert!(w.is_pending());
        assert_eq!((w.pending_space, w.pending_request.as_str(), w.pending_color.as_str()), (Some(4), "make a\nrust cli", "#f5c2e7"));
        // Elsewhere (adopted: the options are cleared anyway), or junk: none.
        assert!(!Window::parse(&row("main", 1, "@7", &set)).unwrap().is_pending());
        for junk in ["", "0", "04", "x"] {
            assert!(!Window::parse(&row(PENDING, 1, "@7", &[("pending_space", junk)])).unwrap().is_pending(), "{junk:?}");
        }
        assert!(fmt().contains("@pending_request") && fmt().contains("@pending_color"));
    }

    /// `@agent_pinned`: unset is None; digits are the pin time; anything
    /// else non-empty still pins (time 0). `@agent_session_id` rides along.
    #[test]
    fn the_pin_and_the_session_id() {
        let w = |pin: &str| Window::parse(&row("main", 1, "@1", &[("pinned", pin), ("session_id", " abc-1 ")])).unwrap();
        assert_eq!(w("").pinned, None);
        assert_eq!(w("1792418628").pinned, Some(1_792_418_628));
        assert_eq!(w(" 12 ").pinned, Some(12));
        assert_eq!(w("yes").pinned, Some(0));
        assert_eq!(w("").session_id, "abc-1");
        assert!(fmt().contains(&format!("{}\x1f{}\x1f{}\x1f", guarded("#{@agent_pinned}"), guarded("#{@agent_session_id}"),
            guarded("#{@pin_key}"))));
        assert_eq!(Window::parse(&row("main", 1, "@1", &[("pin_key", " 3 ")])).unwrap().pin_key, "3");
    }

    /// `@agent_paused` folds into the state: done / idle read paused, a
    /// window still running or asking keeps its live state, `paused` as
    /// written stays paused, and a stray flag on a plain shell is nothing.
    #[test]
    fn the_pause_flag_folds_into_the_state() {
        let st = |state: &str, flag: &str| Window::parse(&row("main", 1, "@1", &[("state", state), ("paused", flag)])).unwrap();
        for (state, flag, want) in [
            ("paused", "", "paused"),
            ("paused", "1792418628", "paused"),
            ("done", "1792418628", "paused"),
            ("idle", "1792418628", "paused"),
            ("running", "1792418628", "running"),
            ("needs-input", "1792418628", "needs-input"),
            ("failed", "1792418628", "failed"),
            ("", "1792418628", ""),
            ("done", "", "done"),
            ("idle", "", "idle"),
        ] {
            let w = st(state, flag);
            assert_eq!(w.state, want, "{state:?} + {flag:?}");
            assert_eq!(w.paused, flag);
        }
        assert!(fmt().contains(&guarded("#{@agent_paused}")));
    }

    #[test]
    fn slots() {
        assert!(fmt().contains(&guarded("#{@agent_slot}")) && fmt().contains(&guarded("#{@agent_pending}")));
        assert!(fmt().contains(&guarded("#{@agent_key}")) && fmt().contains(&guarded("#{@agent_mru_prev}")));
        assert!(fmt().contains(&guarded("#{@space_home}")));
        assert!(fmt().contains(&format!("{}\x1f{}\x1f{}\x1f{}\x1f{PANE_FLAGS}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f", guarded("#{@space_index}"),
            guarded("#{@space_hidden}"), guarded("#{@space_color}"), guarded("#{@stash_sel}"), guarded("#{@agent_rollout}"),
            guarded("#{@agent_paused}"), guarded("#{@agent_pinned}"), guarded("#{@agent_session_id}"), guarded("#{@pin_key}"))));
        // Then a pending space's options, the raised ask's flag, the limit
        // and the harness, then Mack's last prompt, then the stash's freeze
        // and wake, then the kids' options, then the snooze's wake mark.
        assert!(head().ends_with(&format!("{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}", guarded("#{@pending_space}"),
            guarded("#{@pending_request}"), guarded("#{@pending_color}"), guarded("#{@agent_ask_bg}"), guarded("#{@agent_limit}"),
            guarded("#{@agent_limit_lifted}"), guarded("#{@agent_harness}"), guarded("#{@thread_at}"), guarded("#{@stash_frozen}"),
            guarded("#{@stash_cold}"), guarded("#{@stash_wake}"), kids_tail(), guarded("#{@snooze_back}"))));
        let s = Snapshot::parse(&row("main", 1, "@1", &[("rollout", "/x/rollout-1.jsonl")]));
        assert_eq!(s.windows[0].rollout, "/x/rollout-1.jsonl");
        let s = Snapshot::parse(&row("main", 1, "@1", &[("space_color", " #f9e2af "), ("stash_sel", "1")]));
        assert_eq!((s.windows[0].space_color.as_str(), s.windows[0].stash_sel), ("#f9e2af", true));
        let s = Snapshot::parse(&[row("main", 1, "@1", &[("home", "1")]), row("main", 2, "@2", &[("home", "0")])].join("\n"));
        assert_eq!((s.windows[0].home, s.windows[1].home), (true, false));
        // The session's space number and hidden mark, on each of its rows.
        let s = Snapshot::parse(&[row("a", 1, "@1", &[("space_index", "3")]), row("b", 1, "@2", &[("space_index", "x")]),
            row("c", 1, "@3", &[("space_hidden", "1")])].join("\n"));
        let got: Vec<_> = s.windows.iter().map(|w| (w.space_index, w.space_hidden)).collect();
        assert_eq!(got, [(Some(3), false), (None, false), (None, true)]);
        // The menu's letter and the global MRU pair ride in the same rows.
        let s = Snapshot::parse(&[row("main", 1, "@1", &[("key", "f"), ("mru_cur", "@4"), ("mru_prev", " @2 ")]),
            row("main", 2, "@2", &[("mru_cur", "@4"), ("mru_prev", "@2")])].join("\n"));
        assert_eq!((s.windows[0].key.as_str(), s.windows[1].key.as_str()), ("f", ""));
        assert_eq!(s.mru(), ("@4", "@2"));
        assert_eq!(Snapshot::default().mru(), ("", ""));
        for (raw, want) in [("1", Some(1)), ("7", Some(7)), ("12", Some(12)), ("999999999", Some(999_999_999)),
            ("007", None), ("1000000000", None), ("", None), ("0", None), ("00", None), ("-3", None), ("+3", None),
            (" 3", None), ("3 ", None), ("3a", None), ("x", None), ("1.5", None), ("4294967296", None), ("٣", None)] {
            assert_eq!(parse_slot(raw), want, "{raw:?}");
            let w = Window::parse(&row("main", 1, "@1", &[("slot", raw)])).unwrap();
            assert_eq!(w.slot, want, "{raw:?}");
        }
        // A newline in the option is a stand-in in the row: junk, never a split row.
        let lf = LF_STANDIN.to_string();
        let s = Snapshot::parse(&row("main", 1, "@1", &[("slot", &format!("3{lf}4"))]));
        assert_eq!((s.windows.len(), s.windows[0].slot), (1, None));
    }

    /// A space home's dashboard pane (`@space_dash_pane`): never counted;
    /// the path is the shell's even while the dashboard is active; focus
    /// and captures go to the shell pane.
    #[test]
    fn dashboard_panes_are_filtered() {
        assert_eq!(guarded(PANE_FLAGS), PANE_FLAGS);
        assert!(fmt().contains(&path_format()) && path_format().contains(&guarded("#{pane_current_path}")));
        // Sorted by pane_index (tmux loops in creation order); junk skipped.
        assert_eq!(parse_pane_flags("p2%9 D0%3 p1%4 x3%5 A4% p5%x A%6 p%7"), [
            Pane { id: "%3".into(), index: 0, active: true, dash: true, pid: None },
            Pane { id: "%4".into(), index: 1, active: false, dash: false, pid: None },
            Pane { id: "%9".into(), index: 2, active: false, dash: false, pid: None },
        ]);
        // With the pane's pid (today's format); a junk pid drops the token.
        assert_eq!(parse_pane_flags("A0%3:4242 p1%4:x p2%5:"), [
            Pane { id: "%3".into(), index: 0, active: true, dash: false, pid: Some(4242) },
        ]);
        let sep = PATH_SEP.to_string();
        assert_eq!(dash_path("/plain path"), "/plain path");
        assert_eq!(dash_path(&format!("2 /b c{sep}1 /a b{sep}")), "/a b");
        assert_eq!(dash_path(&format!("x /a{sep}")), "");
        // The home: dashboard on top (active), the shell below.
        let w = Window::parse(&row("main", 0, "@1", &[("home", "1"), ("panes", "2"), ("pane_flags", "D0%3 p1%4 "),
            ("path", &format!("1 /shell/cwd{sep}"))])).unwrap();
        assert_eq!((w.panes, w.path.as_str(), w.has_dash()), (1, "/shell/cwd", true));
        assert_eq!((w.focus_pane(), w.capture_target().as_str()), (Some("%4"), "%4"));
        // The shell active: nothing to move; captures still skip the dashboard.
        let w = Window::parse(&row("main", 0, "@1", &[("panes", "3"), ("pane_flags", "d0%3 p1%4 A2%5 "), ("path", "/b")]))
            .unwrap();
        assert_eq!((w.panes, w.path.as_str(), w.focus_pane(), w.capture_target().as_str()), (2, "/b", None, "%5"));
        // Several shells under an active dashboard, a newer pane at the
        // lower index (split above): the lowest-indexed one's path and pane.
        let w = Window::parse(&row("main", 0, "@1", &[("pane_flags", "D0%3 p2%4 p1%5 "),
            ("path", &format!("2 /old{sep}1 /new{sep}"))])).unwrap();
        assert_eq!((w.panes, w.path.as_str(), w.focus_pane()), (2, "/new", Some("%5")));
        // Only a dashboard: no pane counted, no other pane to go to.
        let w = Window::parse(&row("main", 0, "@1", &[("pane_flags", "D0%3 "), ("path", "")])).unwrap();
        assert_eq!((w.panes, w.focus_pane(), w.capture_target().as_str()), (0, None, "@1"));
        // No dashboard: window_panes stands, the window is its own target.
        let w = Window::parse(&row("main", 0, "@1", &[("panes", "2"), ("pane_flags", "A0%1 p1%2 ")])).unwrap();
        assert_eq!((w.panes, w.has_dash(), w.focus_pane(), w.capture_target().as_str()), (2, false, None, "@1"));
        // A row without the tokens: window_panes, as before.
        let w = Window::parse(&row("main", 0, "@1", &[("panes", "4")])).unwrap();
        assert_eq!((w.panes, w.pane_list.len()), (4, 0));
    }

    #[test]
    fn sockets() {
        assert_eq!(Socket::parse(""), None);
        assert_eq!(Socket::parse("agentui-test"), Some(Socket::Name("agentui-test".into())));
        assert_eq!(Socket::parse("/tmp/s"), Some(Socket::Path("/tmp/s".into())));
        let p = Socket::Name("x".into()).path();
        assert!(p.ends_with(format!("tmux-{}/x", uid())), "{p:?}");
        let t = Tmux::with_socket(Some(Socket::Name("n".into())));
        let c = t.command();
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["-u", "-L", "n"]);
    }
}
