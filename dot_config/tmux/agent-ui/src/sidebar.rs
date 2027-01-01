//! `agent-ui sidebar`: the herdr-style agent sidebar in a WezTerm split beside
//! the tmux client (CMD+B toggles it). It replaces agent-roster.py `--strip`:
//! the plumbing below is a port of its `Strip` class, while the layout
//! ([`layout`]) is its own: NEEDS YOU, then the agents (the body), then a
//! compact spaces list.
//!
//! ```text
//! agent-ui sidebar [--client <tty>] [--tmux-pane <id>] [--wezterm <path>]
//! agent-ui sidebar --once <W>x<H> [--client <tty>] [--mode full|compact|rail]
//! ```
//!
//! - **Client.** Found, not passed ([`WeztermLink`]): the other pane in this
//!   WezTerm tab whose tty is an attached tmux client; re-resolved while it is
//!   missing. `--client` pins it (tests, screenshots).
//! - **Never alone.** Once its client has been seen, the sidebar exits as
//!   soon as that client process exits (detach, exit, or its pane closed):
//!   a kqueue NOTE_EXIT on `#{client_pid}` ([`term::ProcWatch`]), polled
//!   with everything else, so it costs nothing until it fires; a snapshot
//!   that no longer lists the client says the same. While no client is
//!   resolved, a `wezterm cli list` that finds the CMD+B pane gone, or
//!   nothing else in the tab, ends it too ([`wezterm::alone_in`]).
//! - **Clicks only.** A left press acts on what was drawn at that cell
//!   ([`Target`]), resolved against the frame ON SCREEN; a plain RIGHT
//!   press on an agent row or NEEDS YOU card parks that window (`stash.sh
//!   stash <win>`), a MIDDLE press there pins or unpins it ([`crate::pins`]:
//!   the PINNED section), `PARKED N` opens prefix h's stash picker
//!   ([`stash_command`]), and a dormant space header's fold chip (its
//!   counts and `▸` / `▾`) keeps that space open or lets it fold again
//!   ([`fold`]; the rest of the header still goes home). Every click hands
//!   focus straight back to the tmux pane first (Strip.handle → focus_back),
//!   and any key that lands here is forwarded there. The wheel does nothing:
//!   nothing scrolls.
//! - **Scope.** `@spaces` / `@strip_scope` (globals, read in the same
//!   snapshot call): "space" shows only the client's session; "active"
//!   every space but the dormant ones; "all" every session
//!   ([`crate::view::Scope`]). Option-Shift-V (ESC V) or a click on the
//!   header title (once the scope is a thing) moves it one step along the
//!   cycle (space → active → all → space) and persists it, then posts
//!   [`notice::FOCUS_NOTICE`] so every other sidebar follows at once.
//! - **View.** `@sidebar_view` (global, same snapshot call): `inbox` draws
//!   the body by state over every space, else by space
//!   ([`crate::bands::View`]). Option-V (ESC v) flips it the same way
//!   ([`App::toggle_view`]; tmux's own M-v runs scripts/sidebar-view.sh).
//!   ESC v and ESC V are the keys NOT forwarded.
//! - **Cadence: told, not polling.** The loop sleeps in poll(2) on stdin,
//!   the signal pipe, the Darwin notice fds ([`notice`]: the agent-state
//!   notice and the focus notice, one fd each), the insight notice's fd
//!   (the server's insight publisher wrote a result: read with no
//!   snapshot, [`crate::insight::Board`]) and the client's exit watch. A
//!   notice schedules one snapshot [`notice::DEBOUNCE`] later (a burst is
//!   one refresh); a focus notice first reads the width mode at once (one
//!   `display-message`, below). A click that moves refreshes at once. The
//!   timer is only a safety net: [`FALLBACK`] (5 s), or [`TICK`] (0.5 s)
//!   when there is no notice fd. A redraw happens only when the rendered
//!   buffer changed.
//! - **The spinner.** While the frame on screen shows a working agent's
//!   spinner ([`Frame::spin`]) the loop also wakes every [`SPIN_EVERY`]
//!   (8 fps) to lay the SAME view out again with the next frame: no
//!   snapshot, no tmux call, and ratatui's diff writes only the spinner
//!   cells. Nothing working on screen: no such wakeup at all.
//! - **Key tables.** tmux posts the focus notice on ENTERING a key table
//!   (prefix, ⌥W's `jump`) but nothing on leaving it, so while a refresh
//!   shows the client outside `root` the sidebar re-reads just
//!   `#{client_key_table}` every 150 ms, for at most 10 s per table entered
//!   (later notices in the same table never extend it), and refreshes once
//!   when it changes ([`status::KeyPoll`]). In `root`: no polling.
//! - **Lifecycle.** The marker CMD+B finds the pane by is written once,
//!   before the alternate screen; SIGHUP / SIGTERM (CMD+B's kill-pane) or a
//!   closed tty end it quietly, with the terminal restored.
//! - **The whole UI.** While any sidebar is open the tmux status line is
//!   hidden and its content drawn here ([`status`]: the usage panel with
//!   the meters, the stale save, the prefix / ⌥W / selection marks; the
//!   spaces buttons); the
//!   registry behind `@sidebar_open` restores it when the last one leaves.
//!   The leader also keeps `@sidebar_width` (its columns + the divider), so
//!   tmux.conf.tmpl's `@popup_x` centres popups on the whole WezTerm row.
//!   Agent and shell rows carry their lifetime letters (`@agent_key`, one
//!   pool shared with the menu and ⌥W, persisted like it).
//! - **Toasts.** scripts/notify.sh, the replacement for `tmux
//!   display-message` while a sidebar is open, writes `@toast` and posts the
//!   focus notice; the refresh that follows reads it in the one snapshot and
//!   draws the live ones as cards stacked over the top of the frame
//!   ([`layout`]'s Toasts). Each stays until its deadline; the loop wakes
//!   at the earliest one to draw the frame without it (no polling); a click
//!   on a card dismisses that toast here only. The registry
//!   also keeps `@sidebar_clients` (which clients have a sidebar), so the
//!   script knows when to fall back to `display-message`.
//! - **Width mode.** Full, compact or rail ([`mode`]): what the client's
//!   current window wants (its `@sidebar_mode_pin`, else compact while it
//!   holds a wide viewer), read from the snapshot's client row. The sidebar
//!   lays itself out in that mode and tells WezTerm (the
//!   `agent_strip_mode` user var, [`wezterm::mode_var`]: written once at
//!   start, then only when it changes, flushed the moment the mode
//!   switches: before the rest of the refresh and the frame), whose
//!   wezterm.lua resizes the split. Every change applies AT ONCE, on the
//!   first read that sees it, with no settle: a hop to another window, a
//!   pin (⌘⇧B, `agent-ui sidebar-mode`), a PDF opening or closing. A fast
//!   burst of hops may resize at each one (accepted: the switch must be
//!   instant); a read that wants the mode shown changes nothing. That read
//!   is, on a focus notice, ONE `display-message` of the client's window's
//!   pin and wideness, done before the notice's debounce
//!   ([`App::probe_mode`]); then every refresh's snapshot, first thing
//!   after it ([`App::follow_mode`]). Mouse motion and hover never switch.
//! - **`--once WxH`** prints one frame in ANSI colour and exits: no
//!   alternate screen, no marker, no mouse (screenshots, tests). `--mode`
//!   picks the width mode; without it, `--client`'s window's, else full.

pub mod activity;
pub mod fold;
mod input;
pub mod layout;
pub mod meter;
pub mod mode;
pub mod notice;
pub mod order;
pub mod pause;
pub mod status;
pub(crate) mod term;

pub use layout::{layout, Frame, Opts, Row, Seg, Target};

use crate::actions::{sh_quote, watcher_age, Actions};
use crate::menu::letters::{self, KeyMemo, Write as KeyWrite};
use crate::proc;
use crate::text;
use crate::tmux::{Snapshot, Socket, Tmux, HOLD};
use crate::view::BuildArgs;
use crate::view::{Core, ViewModel};
use crate::wezterm::{self, WeztermLink, MOUSE_OFF, MOUSE_ON};
use notice::Notices;
use status::{Bar, Keeper, KeyPoll, Registry};
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::Terminal;
use std::collections::HashSet;
use std::io::{self, Stdout, Write};
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode};
use std::time::{Duration, Instant};

/// The fast safety-net tick, with no notice fd at all.
pub const TICK: Duration = Duration::from_millis(500);
/// The spinner's frame time (8 fps), only while one is on screen.
pub const SPIN_EVERY: Duration = Duration::from_millis(125);
/// The safety-net poll when notices tell us about every change.
pub const FALLBACK: Duration = Duration::from_secs(5);
/// The tmux global holding the scope (`space` | `all`; unset: by `@spaces`).
pub const SCOPE_OPTION: &str = "@strip_scope";
/// The tmux global holding the body's view (`inbox` | `spaces`; unset:
/// spaces): [`crate::bands::View::of`].
pub const VIEW_OPTION: &str = "@sidebar_view";
/// agent-roster.py `ESC_WAIT`: how long a cut-off report waits for its rest.
const ESC_WAIT: Duration = Duration::from_millis(25);
/// How long a footer message stays.
const SAY_FOR: f64 = 4.0;
/// How long the pause banner's void chip stays armed after its first click
/// ([`Target::Void`]): a second click within it voids, else it reverts.
pub const VOID_ARM: Duration = Duration::from_secs(3);
/// How long after arming the armed chip ignores clicks: a confirm is a
/// second, deliberate click, never the tail of a fast double click.
pub const VOID_FLOOR: Duration = Duration::from_millis(700);

/// The pause banner's void chip, armed by a first click ([`App::void`]).
#[derive(Debug, Clone, PartialEq)]
struct VoidArm {
    /// When (a re-arm starts it over).
    at: Instant,
    /// The settled phase it was armed on.
    phase: pause::Phase,
    /// The pause it was armed on: `paused.json`'s `paused_at` as written
    /// ([`pause::Reader::stamp`]).
    stamp: Option<String>,
}

const USAGE: &str = "usage: agent-ui sidebar [--client <tty>] [--tmux-pane <id>] [--wezterm <path>]
       agent-ui sidebar --once <W>x<H> [--client <tty>] [--mode full|compact|rail] [--void-armed] [--kids-open <win>[,<win>...]]
       agent-ui sidebar --repair [-v]";

fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let i = args.iter().position(|a| a == flag)?;
    args.get(i + 1).map(String::as_str)
}

/// Typed bytes with every Option-V (ESC v: the view toggle) and Option-
/// Shift-V (ESC V: the scope cycle) taken out → (the rest, those keys in
/// order, `v` / `V`), as tmux's own M-v / M-V do (spaces.conf,
/// scripts/sidebar-view.sh). CSI `ESC [ v` is not one, and neither is
/// Option-S (tmux's M-s): those are forwarded. (agent-roster.py's
/// `SCOPE_KEY`, both cases the scope, is the legacy fallback's.)
fn take_scope_keys(stray: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let (mut out, mut keys, mut i) = (Vec::with_capacity(stray.len()), Vec::new(), 0);
    while i < stray.len() {
        if stray[i] == 0x1b && matches!(stray.get(i + 1), Some(b'v' | b'V')) {
            keys.push(stray[i + 1]);
            i += 2;
        } else {
            out.push(stray[i]);
            i += 1;
        }
    }
    (out, keys)
}

/// `34x58` → (34, 58).
fn parse_size(s: &str) -> Option<(u16, u16)> {
    let (w, h) = s.split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

pub fn run(tmux: Tmux, args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--repair") {
        // Dead sidebars out of @sidebar_pids / @sidebar_open; the status line
        // hidden while any is open (again, after a reload's `status on`),
        // back once none is. For tmux hooks (client-attached, a reload): two
        // tmux calls, no output, always status 0, since a run-shell hook shows
        // output or a failure in view mode. `-v` prints the count.
        let n = Registry::new(&tmux).repair();
        if args.iter().any(|a| a == "-v") {
            println!("{}", n.map_or("?".into(), |n| n.to_string()));
        }
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--once") {
        let Some(size) = arg_after(args, "--once").and_then(parse_size) else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        return once(tmux, args, size);
    }
    match live(tmux, args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("agent-ui sidebar: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `--once WxH`: one frame, branches given a moment to land (like `dump`).
fn once(tmux: Tmux, args: &[String], (w, h): (u16, u16)) -> ExitCode {
    // `--mode`: that width mode (a bad or missing word: usage).
    let asked = match args.iter().any(|a| a == "--mode") {
        true => match arg_after(args, "--mode").and_then(mode::Mode::parse) {
            Some(m) => Some(m),
            None => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        },
        false => None,
    };
    let mut core = Core::new(tmux.clone());
    core.git.branch_wait = Duration::from_millis(500);
    core.snapshot = tmux.snapshot();
    let client = match arg_after(args, "--client") {
        Some(c) => Some(c.to_string()),
        None => {
            // Inside a WezTerm pane: the client next to it, as the live sidebar would.
            let own = std::env::var("WEZTERM_PANE").ok().filter(|s| !s.is_empty());
            let mut link = WeztermLink::new(wezterm::wezterm_exe(arg_after(args, "--wezterm")), None, None, own.clone());
            if own.is_some() {
                link.resolve(&core.snapshot, text::now());
            }
            link.client
        }
    };
    // The status block from the RAW snapshot (a space's home is its shell 1).
    let bar = Bar::build(&core.snapshot, client.as_deref());
    // The pause banner from the RAW snapshot too (the script reads the
    // window options as tmux holds them).
    let mut reader = pause::Reader::home();
    let pause = reader.phase(&pause::windows(&core.snapshot));
    let glow_off = reader.glow_off();
    // (`--void-armed`, for previews: the banner as a first click on its
    // void chip leaves it.)
    let void_armed = args.iter().any(|a| a == "--void-armed");
    // (`--kids-open @1,@4`, for previews: those parents' families open, as
    // a click on their chips leaves them.)
    let kids_open: Vec<String> =
        arg_after(args, "--kids-open").map(|s| s.split(',').map(str::trim).filter(|w| !w.is_empty()).map(String::from).collect()).unwrap_or_default();
    hide_homes(&mut core.snapshot);
    // The stamps kept across a restore, read only ([`crate::stamps`]).
    crate::stamps::apply_once(crate::stamps::store_for(&core.tmux).as_deref(), &mut core.snapshot, text::now(),
        &crate::pins::LiveProcs);
    // Letters as the live sidebar would assign them; `--once` never writes.
    let (mut view, _) = build_view(&mut core, client.as_deref(), None);
    activity::Activity::home().apply(&mut view);
    // The spaces Mack keeps open by hand (read only: `--once` never writes).
    fold::Store::new(fold::store_for(&core.tmux)).apply(&mut view);
    // The insight read once, here (the live sidebar's worker would; none
    // with $AGENT_UI_NO_INSIGHT).
    if !crate::insight::disabled() {
        crate::insight::fill(&mut view, &crate::insight::Engine::home().update(&core.snapshot, text::now()));
    }
    // Else the mode `--client`'s window shows (its pin, else auto), else full.
    let mode = asked.unwrap_or_else(|| once_mode(&core.snapshot, arg_after(args, "--client")));
    let opts = Opts { msg: None, bar, spin: 0, now: None, pause, void_armed, glow_off, kids_open, mode, meter_img: false };
    let frame = layout(&view, w, h, &opts);
    let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
    layout::paint(&frame, &mut buf);
    let mut out = io::stdout().lock();
    let _ = out.write_all(layout::to_ansi(&buf).as_bytes());
    ExitCode::SUCCESS
}

/// `--once`'s mode without `--mode`: the one `client`'s current window
/// shows ([`crate::tmux::Status::mode`]); full with no `--client`, or one
/// the snapshot does not list.
fn once_mode(snap: &Snapshot, client: Option<&str>) -> mode::Mode {
    client.and_then(|c| snap.client(c)).map_or(mode::Mode::Full, |c| c.status.mode())
}

/// Spaces' home windows (`@space_home` 1, a space's landing screen) are
/// never agents here, in any scope: whatever agent options one carries are
/// dropped, so nothing counts or lists it.
pub(crate) fn hide_homes(snap: &mut Snapshot) {
    for w in snap.windows.iter_mut().filter(|w| w.home) {
        for f in [&mut w.state, &mut w.workflow, &mut w.cua, &mut w.summary, &mut w.detail, &mut w.detail_kind, &mut w.paused] {
            f.clear();
        }
    }
}

/// The view. Git: a branch (cheap file reads, cached) for the spaces the
/// agents section draws a rule for; never `git status` (the compact spaces
/// list has no git line). No event log. A home window the client sits on is
/// never an agent row (with `@spaces` off it would be the classic one).
///
/// Letters: [`letters::of_view`], THE assignment the agents menu runs too, on
/// the unscoped view; every agent row, shell row and NEEDS YOU card gets its
/// letter.
/// `keys`: the live sidebar's in-flight `@agent_key` writes; the writes
/// returned are the ones to send (None: `--once`, nothing to send).
pub(crate) fn build_view(core: &mut Core, client: Option<&str>, keys: Option<&mut KeyMemo>) -> (ViewModel, Vec<KeyWrite>) {
    let now = text::now();
    let args = BuildArgs { client, now, collator: &core.collator, git: None, log: Vec::new(), watcher_age: watcher_age() };
    let mut view = ViewModel::build_with(&core.snapshot, args, &mut core.slots);
    // The stashed agents that are no window (PARKED's count holds them too).
    view.add_stashed(core.stashed.entries());
    view.add_closed(&core.stashed);
    let persist = keys.is_some();
    let assigned = letters::of_view(&core.snapshot, &view, keys);
    let letter = |a: &mut crate::view::Agent| a.letter = assigned.letters.get(&a.window_id).copied();
    // Agents and shells alike (one pool): a shell row shows its letter too.
    view.spaces.iter_mut().flat_map(|s| s.agents.iter_mut().chain(s.plain.iter_mut())).for_each(letter);
    // (A parent's card standing in for its asking child names the child's letter.)
    view.needs.iter_mut().for_each(|n| {
        letter(&mut n.agent);
        n.via.iter_mut().for_each(letter);
    });
    // The pins' ⌥W digit, as the frame shows them (the live sidebar stores them:
    // App::store_pin_keys).
    crate::view::Agent::set_pin_keys(&mut view, &crate::pins::pin_keys(&core.snapshot));
    view.apply_scope(&core.snapshot);
    let homes: HashSet<&str> = core.snapshot.windows.iter().filter(|w| w.home).map(|w| w.id.as_str()).collect();
    let scoped = view.scope.session.clone();
    for sp in view.spaces.iter_mut() {
        if !homes.is_empty() {
            let (gone, kept): (Vec<_>, Vec<_>) = sp.agents.drain(..).partition(|a| homes.contains(a.window_id.as_str()));
            sp.agents = kept;
            if !gone.is_empty() {
                sp.plain.extend(gone);
                sp.plain.sort_by_key(|a| a.index);
            }
        }
        // (A pending space has no folder yet: no branch.)
        if (!sp.agents.is_empty() || scoped.as_ref() == Some(&sp.name)) && sp.pending.is_none() {
            sp.branch = core.git.branch(&sp.path, now);
        }
    }
    (view, if persist { assigned.writes } else { Vec::new() })
}

/// One cell's size in pixels (width, height), as the terminal reports its
/// window (TIOCGWINSZ: WezTerm fills in the pixels); None when it does not,
/// or the cell would be too small to draw a line in.
fn cell_px() -> Option<(u16, u16)> {
    let s = crossterm::terminal::window_size().ok()?;
    if s.columns == 0 || s.rows == 0 {
        return None;
    }
    let (w, h) = (s.width / s.columns, s.height / s.rows);
    (w >= 4 && h >= 8).then_some((w, h))
}

/// The cells under the meter pictures `place` ((row, first cell, cells)
/// each) as `on_screen` holds them, to write again: a cell written over
/// drops the picture it carried, and the diff never writes these (blank
/// before and after), so this is how a picture that moved or went is wiped
/// without clearing the screen. Cells outside the buffer are skipped.
fn picture_cells<'a>(on_screen: &'a Buffer, place: &[(u16, u16, u16)]) -> Vec<(u16, u16, &'a ratatui::buffer::Cell)> {
    let mut out = Vec::new();
    for &(y, x0, n) in place {
        for x in x0..x0.saturating_add(n) {
            if let Some(c) = on_screen.cell((x, y)) {
                out.push((x, y, c));
            }
        }
    }
    out
}

/// The menu popup's `-w`: tmux.conf's menu cap (at most 100 columns, the
/// whole client when narrower). display-popup neither expands formats in
/// `-w` nor clamps a width wider than the client (it fails), so the client's
/// width is asked for first; unknown → the old 75%.
pub fn popup_width(client_cols: Option<u16>) -> String {
    match client_cols {
        Some(c) if c > 0 => c.min(100).to_string(),
        _ => "75%".into(),
    }
}

/// `… more` / `+K` / the idle fold: the agents menu (prefix q's) as a popup on the sidebar's
/// client (Strip.open_menu → `roster_popup_argv`): this binary's `menu`
/// (`exe`, pointed at the same server; `-B`, since it draws its own border
/// and title). `width` is [`popup_width`]'s.
pub fn menu_command(tmux: &Tmux, client: &str, exe: &std::path::Path, tab: Option<&str>, width: &str) -> Command {
    let mut c = tmux.command();
    // -x: centred on the whole WezTerm row, this sidebar's columns included
    // (tmux.conf.tmpl's @popup_x, as prefix q's binding).
    c.args(["display-popup", "-c", client, "-E", "-w", width, "-h", "75%", "-x", status::POPUP_X]);
    // The Rust menu draws its own rounded border and title: no popup border.
    c.arg("-B").arg(exe);
    match &tmux.socket {
        Some(Socket::Name(s) | Socket::Path(s)) => {
            c.args(["--socket", s]);
        }
        None => {}
    }
    c.args(["menu", "--client", client]);
    if let Some(t) = tab {
        c.args(["--tab", t]);
    }
    c
}

/// `PARKED N`: exactly what prefix h runs (tmux.conf.tmpl `bind-key h
/// run-shell "…/stash.sh unstash '' '#{client_name}'"`), with the sidebar's
/// client in place of `#{client_name}`. A foreground run-shell, as there: the
/// script raises the picker with `display-popup -c <client>` and returns when
/// it closes, so the sidebar spawns it detached and reaps it on refresh.
pub fn stash_command(tmux: &Tmux, client: &str, scripts: &std::path::Path) -> Command {
    let stash = scripts.join("stash.sh");
    let mut c = tmux.command();
    c.args(["run-shell", &format!("{} unstash '' {}", sh_quote(&stash.to_string_lossy()), sh_quote(client))]);
    c
}

/// The shelf's CLOSED line ([`Target::Restore`]): exactly what prefix X runs
/// (tmux.conf.tmpl `bind X run-shell "…/closed-tabs.sh pick-popup
/// '#{session_id}' '#{client_tty}'"`), with the sidebar's client for the
/// tty and no session: closed-tabs.sh's `fallback_session` reads the
/// client's own session from the tty when a reopened tab needs one (no tmux
/// call here). Foreground, as [`stash_command`]: the script raises ⌘Z's
/// backlog picker with `display-popup -c <client>`.
pub fn restore_command(tmux: &Tmux, client: &str, scripts: &std::path::Path) -> Command {
    let closed = scripts.join("closed-tabs.sh");
    let mut c = tmux.command();
    c.args(["run-shell", &format!("{} pick-popup '' {}", sh_quote(&closed.to_string_lossy()), sh_quote(client))]);
    c
}

/// THE MASTER's row ([`Target::Master`]): `master.sh show <client>`, which
/// takes that client to the master, starting it when it is not running, and
/// does nothing when it is there already (⌥W ⌥W's `go` would take it back,
/// so a double click would end where it began). Foreground, as
/// [`stash_command`]: the sidebar spawns it detached. Quiet: the script says
/// its own failures, and a nonzero run-shell would put his pane in view mode.
pub fn master_command(tmux: &Tmux, client: &str, scripts: &std::path::Path) -> Command {
    let master = scripts.join("master.sh");
    let mut c = tmux.command();
    c.args(["run-shell", &status::quiet(&format!("{} show {}", sh_quote(&master.to_string_lossy()), sh_quote(client)))]);
    c
}

/// A card's diff badge ([`Target::Diff`]): `agent-ui [--socket S] diff
/// <win> [--client <tty>]`, this binary against the same server (it raises
/// its own popup on the client). None without this binary's path.
pub fn diff_command(tmux: &Tmux, client: Option<&str>, exe: Option<&std::path::Path>, win: &str) -> Option<Command> {
    let mut c = Command::new(exe?);
    if let Some(Socket::Name(s) | Socket::Path(s)) = &tmux.socket {
        c.args(["--socket", s]);
    }
    c.args(["diff", win]);
    if let Some(cl) = client {
        c.args(["--client", cl]);
    }
    Some(c)
}

/// How long a right-click park waits to see its window reach the stash
/// before the footer stops tracking it.
const PARK_WATCH: f64 = 15.0;

/// How long a right-clicked row says `parking…` on this sidebar's word alone:
/// stash.sh marks the tab itself first thing (`@tab_busy`), and from then on
/// its mark is what shows (and its clearing it a refusal). Longer with no
/// mark: it refused between two snapshots, or never ran.
const PARK_ACK: Duration = Duration::from_millis(1500);
/// How long an answered card keeps `allowing…` once the answer went out, for
/// the snapshot that takes the card away.
const ANSWER_SETTLE: Duration = Duration::from_secs(1);
/// How long a closing sidebar waits for the answers still out
/// ([`App::finish_answers`]): past a Codex deny's 1.6 s.
const ANSWER_GRACE: Duration = Duration::from_secs(2);
/// No answer runs longer (a thread that died never holds its card).
const ANSWER_MAX: Duration = Duration::from_secs(30);
/// How long after a resume or void click the banner's files are read again
/// every [`SPIN_EVERY`] (the script posts no notice).
const PAUSE_POLL: Duration = Duration::from_secs(6);
/// The refresh while a tab is `starting…`: its agent showing up posts no
/// notice (the watcher unsets `@agent_born` within a second of it).
const STARTING_TICK: Duration = Duration::from_secs(1);

/// A right-click park in flight ([`App::check_park`]).
#[derive(Debug, Clone)]
struct Parking {
    win: String,
    label: String,
    /// When it was asked for, and when to stop watching (epoch seconds).
    asked: f64,
    until: f64,
    /// A snapshot showed the script's own mark on the tab.
    marked: bool,
}

/// What this sidebar just started on a tab ([`crate::view::Agent::local`]),
/// shown at once and until `until` at the latest.
#[derive(Debug, Clone)]
struct Local {
    win: String,
    verb: crate::view::Verb,
    at: Instant,
    until: Instant,
    /// An answer: the prompt it is for ([`crate::answer::prompt_key`]).
    prompt: Option<String>,
}

/// The footer for a right-click on a tab that is already on its way.
fn already(v: crate::view::Verb) -> String {
    format!("already {}", v.word())
}

/// How an answer went: its window and prompt ([`Local`]), what to say.
type Answered = (String, String, Result<String, String>);

/// The targets a press draws a PRESSED frame for, before anything is run:
/// all but the ones that only change this sidebar's own next frame.
fn presses(t: &Target) -> bool {
    !matches!(t, Target::Kids(_) | Target::Void)
}

/// The click targets a left press trusts only once they have settled
/// under the pointer ([`crate::answer::Arrivals`]): an answer chip (it
/// types into an agent), a diff badge (it opens a popup), the pause
/// banner's resume (it messages every paused agent), its held rows (when
/// the held agent stops, the banner settles and its resume row can land
/// right where a held row was) and its void chip, quiet or armed (a click
/// aimed at a row a relayout moved must never arm or confirm a void; and
/// the armed chip is new under the pointer, so a double click on the quiet
/// one never voids), and a lifted rate-limited card's resume chip (it
/// messages an agent).
///
/// The ROWS themselves ([`navigates`]: a jump to an agent, a shell or a
/// space, and a right or middle press's park or pin through
/// [`App::card_at`]) are guarded the same way, per cell too, by what a
/// press there would act on ([`nav_at`], [`App::moved`], [`App::moved_here`]).
fn guarded(t: &Target) -> bool {
    matches!(t, Target::Answer { .. } | Target::Diff(_) | Target::Resume | Target::Held { .. } | Target::Void
        | Target::VoidArmed | Target::LimitResume(_))
}

/// Every cell of `f` whose click target ([`Frame::target`]) is guarded
/// (`g`: [`guarded`], or [`App::guarded_here`]).
fn guarded_cells(f: &Frame, g: impl Fn(&Target) -> bool) -> Vec<((u16, u16), Target)> {
    let mut v = Vec::new();
    for (y, r) in f.rows.iter().enumerate() {
        for (x0, x1, _) in r.targets.iter().filter(|(_, _, t)| g(t)) {
            for x in *x0..*x1 {
                if let Some(t) = r.target_at(x).filter(|t| g(t)) {
                    v.push(((x, y as u16), t.clone()));
                }
            }
        }
    }
    v
}

/// A click target that takes the client somewhere (or, through
/// [`App::card_at`], parks or pins a card): an agent row or NEEDS YOU card
/// ([`Target::Go`]), a shell row ([`Target::Shell`]), a space header or
/// dock row or chip ([`Target::Session`], [`Target::Pending`]); and
/// PARKED's chip ([`Target::Stash`]: the stash picker; the shelf's CLOSED
/// line, [`Target::Restore`], and the master's row, [`Target::Master`],
/// likewise), which reflows with the dock's caps and, under a compact message, moves to the row's start.
/// A press on one that only just moved under the pointer does nothing
/// ([`App::moved_here`]). (Tracked here, not with [`guarded`]'s chips: a
/// row under the message keeps its times, [`Landed`].)
/// An asking KEPT card's question ([`Target::Kept`]) is a card too: it
/// moves with its row like any, and a right / middle press parks / pins it.
fn navigates(t: &Target) -> bool {
    matches!(t, Target::Go { .. } | Target::Shell { .. } | Target::Session(_) | Target::Pending(_) | Target::Stash | Target::Restore | Target::Master | Target::View
        | Target::Scope | Target::Kept(_))
}

/// What a press at cell (x, y) of `f` would go to or act on: the cell's own
/// target when it [`navigates`]; on a card's diff badge or answer chip, the
/// card's whole-row [`Target::Go`]; on a family chip or a strip's `↳`, the
/// PARENT's (the strip's first Go is its first child's pill). What
/// [`App::card_at`] and [`App::moved`] resolve.
fn nav_at(f: &Frame, x: u16, y: u16) -> Option<Target> {
    nav_in(f.rows.get(usize::from(y))?, x).cloned()
}

/// [`nav_at`] on one row, borrowed.
fn nav_in(row: &layout::Row, x: u16) -> Option<&Target> {
    match row.target_at(x)? {
        t if navigates(t) => Some(t),
        Target::Diff(_) | Target::Answer { .. } => row.targets.iter().map(|(_, _, t)| t).find(|t| matches!(t, Target::Go { .. })),
        Target::Kids(win) => row.targets.iter().map(|(_, _, t)| t).find(|t| matches!(t, Target::Go { win: w, .. } if w == win)),
        _ => None,
    }
}

/// The CARD a press resolves to ([`App::card_at`]): an agent row or card
/// ([`Target::Go`]), or an asking KEPT card's question ([`Target::Kept`]),
/// which is that window's card: a Go on it, in the session it is listed
/// under (a shown one, else its first). Anything else is no card.
fn card_of(snap: &crate::tmux::Snapshot, t: Target) -> Option<Target> {
    match t {
        Target::Go { .. } => Some(t),
        Target::Kept(win) => {
            let shown = |w: &&crate::tmux::Window| w.session != crate::tmux::HOLD && !w.space_hidden;
            let session = snap.rows(&win).find(shown).or_else(|| snap.rows(&win).next())?.session.clone();
            Some(Target::Go { win, session })
        }
        _ => None,
    }
}

/// One row's cells as RUNS of the same [`nav_at`] target: (x0, x1, it),
/// left to right. Resolved cell by cell, not span by span: a span that
/// grows or shrinks from a fixed start, or a pill that slides off a
/// whole-row span, changes what its cells resolve to ([`Landed`]).
fn nav_runs(row: &layout::Row) -> Vec<(u16, u16, Target)> {
    let mut v = Vec::new();
    let end = row.targets.iter().map(|(_, x1, _)| *x1).max().unwrap_or(0);
    let mut cur: Option<(u16, &Target)> = None;
    for x in 0..=end {
        let t = if x < end { nav_in(row, x) } else { None };
        if let (Some((_, c)), Some(t)) = (cur, t) {
            if c == t {
                continue;
            }
        }
        if let Some((x0, c)) = cur.take() {
            v.push((x0, x, c.clone()));
        }
        cur = t.map(|t| (x, t));
    }
    v
}

/// One run of a row's cells resolving to the same target: (x0, x1, it,
/// since when).
type Run = (u16, u16, Target, Instant);

/// When each cell's [`nav_at`] target first resolved there, across the
/// frames drawn, kept per row as runs of cells ([`nav_runs`]) with one time
/// each: [`crate::answer::Arrivals`]' rule per cell (a cell keeps its time
/// while the same target stays on it; spinner redraws never restart it),
/// without a map entry per cell every frame. A row a transient overlay
/// covers ([`Frame::said`]: the compact message) keeps the times it had:
/// the row did not move, a line of words sat over it a while.
#[derive(Debug, Default)]
struct Landed {
    rows: std::collections::HashMap<u16, Vec<Run>>,
}

impl Landed {
    /// `f` reached the screen at `now`; its row `kept` (covered) keeps its
    /// old runs, whatever the frame shows there.
    fn update(&mut self, f: &Frame, now: Instant, kept: Option<u16>) {
        let mut next = std::collections::HashMap::new();
        if let Some(y) = kept {
            if let Some(old) = self.rows.remove(&y) {
                next.insert(y, old);
            }
        }
        for (y, row) in f.rows.iter().enumerate() {
            let Ok(y) = u16::try_from(y) else { break };
            if Some(y) == kept {
                continue;
            }
            let old: &[Run] = self.rows.get(&y).map(Vec::as_slice).unwrap_or_default();
            let mut out: Vec<Run> = Vec::new();
            for (a, b, t) in nav_runs(row) {
                // The cells of [a, b) that held `t` keep their times; the
                // rest arrive now.
                let mut x = a;
                for o in old.iter().filter(|o| o.0 < b && o.1 > a && o.2 == t) {
                    let (s, e) = (o.0.max(a), o.1.min(b));
                    if x < s {
                        out.push((x, s, t.clone(), now));
                    }
                    out.push((s, e, t.clone(), o.3));
                    x = e;
                }
                if x < b {
                    out.push((x, b, t, now));
                }
            }
            if !out.is_empty() {
                next.insert(y, out);
            }
        }
        self.rows = next;
    }

    /// `t` has resolved at `cell` for [`crate::answer::SETTLE`] or more by `now`.
    fn settled(&self, (x, y): (u16, u16), t: &Target, now: Instant) -> bool {
        let run = self.rows.get(&y).and_then(|r| r.iter().find(|o| o.0 <= x && x < o.1));
        run.is_some_and(|o| o.2 == *t && now.saturating_duration_since(o.3) >= crate::answer::SETTLE)
    }
}

/// The live sidebar: everything Strip holds between frames.
struct App {
    core: Core,
    actions: Actions,
    link: WeztermLink,
    view: ViewModel,
    /// What is on screen: clicks resolve against it (Strip.targets), and the
    /// buffer is compared to skip identical redraws.
    shown: Frame,
    /// When each answer chip and diff badge on screen first appeared at each
    /// of its cells ([`guarded_cells`]): a left press on one acts only once
    /// that same target has sat there [`crate::answer::SETTLE`]
    /// ([`crate::answer::Arrivals`]; redraws of the spinner never restart it).
    arrivals: crate::answer::Arrivals<Target>,
    /// When each cell first resolved to the row target a press there would
    /// act on ([`nav_at`]: an agent or shell row, a NEEDS YOU card, a space
    /// header, a dock row or chip; a card's chips stand for the card): a
    /// left press (a jump), or a right or middle press on a card (park,
    /// pin), acts only once that cell has resolved to that same target for
    /// [`crate::answer::SETTLE`], so a row that just moved under the pointer
    /// never sends the wrong tab anywhere. A row in place since the frame
    /// before is as instant as ever.
    moved: Landed,
    /// A frame has reached the screen through [`App::show`]: the rows of the
    /// FIRST one count as settled (nothing was under the pointer before it).
    shown_once: bool,
    buf: Option<Buffer>,
    /// Redraw in full next time (SIGWINCH).
    force: bool,
    /// How often focus was handed back, and the last target acted on
    /// (observable state for the tests).
    focus_backs: u32,
    last_act: Option<Target>,
    /// The last right-click park asked for, (window id, session).
    last_park: Option<(String, String)>,
    /// A park in flight: once a snapshot shows the window in the stash, the
    /// footer says `parked <label>`.
    parking: Option<Parking>,
    /// What this sidebar just started on which tabs ([`Local`]).
    local: Vec<Local>,
    /// The press being acted on and its row: drawn pressed
    /// ([`layout::press`]) until the act returns.
    pressed: Option<(Target, u16)>,
    /// The answers' results, from their threads.
    answers: (std::sync::mpsc::Sender<Answered>, std::sync::mpsc::Receiver<Answered>),
    /// How many answers are out.
    answering: usize,
    /// A resume or void was clicked: read the pause files until then, or
    /// until the phase is no longer this one.
    pause_poll: Option<(Instant, Option<pause::Phase>)>,
    /// Roster.say: the footer message and when it expires.
    msg: Option<(String, f64)>,
    /// display-popup clients, reaped on refresh (Strip.children).
    children: Vec<Child>,
    reader: input::Reader,
    exe: Option<PathBuf>,
    /// The Darwin notices this sidebar wakes on ([`notice`]). Live: the
    /// agent-state notice only, the focus notice being [`App::focus_notices`].
    notices: Notices,
    /// The focus notice ([`notice::FOCUS_NOTICE`]), on a fd of its own (a
    /// token says nothing of its name): it refreshes like the others, and
    /// is answered first by [`App::probe_mode`], so a width change never
    /// waits for the debounce.
    focus_notices: Notices,
    /// The insight notice ([`notice::INSIGHT_NOTICE`]), on a fd of its own:
    /// the publisher's new result, read with no snapshot.
    insight_notices: Notices,
    /// The focus notice's name, posted after a scope toggle.
    focus_notice: String,
    /// The client process being watched for its exit.
    watch: Option<term::ProcWatch>,
    /// The client's pid once seen in a snapshot (never for a fake client).
    client_pid: Option<i32>,
    /// The client is gone (or the sidebar is alone in its tab): exit.
    gone: bool,
    /// The last refresh's snapshot failed (nothing listed): everything kept
    /// the one before, and the loop's next refresh is a [`TICK`] away.
    stale: bool,
    /// What the hidden status line showed, from the last snapshot.
    bar: Bar,
    /// The `@agent_key` writes in flight (the live sidebar persists the
    /// letters it assigns, exactly as the menu does).
    keys: KeyMemo,
    persist: bool,
    /// The open-sidebar registry (`@sidebar_open`), once this sidebar is in it.
    registry: Option<Registry>,
    /// When the registry was last repaired from a refresh (at most every 2 s).
    repaired_at: Option<Instant>,
    /// This sidebar's width as last drawn (None before the first frame).
    cols: Option<u16>,
    /// Whether this sidebar is the leader (the lowest live pid in the
    /// registry): it runs the status jobs and keeps `@sidebar_width`.
    leader: bool,
    /// `@sidebar_width` as tmux holds it: the last snapshot's value, or what
    /// this sidebar wrote since.
    width_seen: String,
    /// `@sidebar_cols_full` as tmux holds it: the last snapshot's value, or
    /// what this sidebar wrote since ([`App::sync_cols_full`]).
    cols_full_seen: String,
    /// The narrow modes' columns, (compact, rail), from the last snapshot
    /// ([`status::narrow_cols`]): never published as the full width.
    narrow_cols: (u16, u16),
    /// Runs the status line's `#()` jobs while it is hidden.
    keeper: Keeper,
    /// Re-reads the client's key table while it is not `root` ([`KeyPoll`]).
    keypoll: KeyPoll,
    /// How many cheap key-table reads ran (observable state for the tests).
    key_reads: u32,
    /// The spinner's clock: its frame is the [`SPIN_EVERY`]s since this.
    started: Instant,
    /// The toasts a click dismissed here ([`status::Toast::id`]): never
    /// drawn again. Only ids `@toast` still holds are kept (at most
    /// [`DISMISSED_MAX`]).
    dismissed: Vec<status::ToastId>,
    /// The working agents' activity blurbs ([`activity`]), cached.
    activity: activity::Activity,
    /// Every agent's diff, doing line and context ([`crate::insight`]):
    /// worked out on its own thread by the ONE sidebar of this server that
    /// holds the publisher's lock, mirrored by the others
    /// ([`crate::insight::Board`]).
    board: crate::insight::Board,
    /// The board's generation the view holds ([`App::take_insights`]).
    insight_gen: u64,
    /// (`#{start_time}`, the server's insight key) last worked out
    /// ([`App::insight_key`]).
    server_key: Option<(String, String)>,
    /// The pause key's files, re-parsed only when they change ([`pause`]).
    pause: pause::Reader,
    /// The working and existing window ids (and the server's start) of the
    /// last snapshot that listed any window (a failed snapshot proves
    /// nothing about the pause).
    pause_windows: pause::Windows,
    /// The pause banner's phase, as of the last read.
    pause_phase: Option<pause::Phase>,
    /// The saved set's glow is dismissed ([`pause::Reader::glow_off`]): the
    /// banner says `glow off`.
    glow_off: bool,
    /// Which pause the banner shows: `paused.json`'s `paused_at` as written
    /// ([`pause::Reader::stamp`]), as of the last read.
    pause_stamp: Option<String>,
    /// The banner's void chip, armed by a first click. Armed for
    /// [`VOID_ARM`], and only while the phase and the pause are still the
    /// ones it was armed on ([`App::void_armed`]).
    void: Option<VoidArm>,
    /// The last `agent-pause.py` line the banner handed `run-shell -b`
    /// (resume or void; observable for the tests).
    pause_ran: Option<String>,
    /// The last toast action ([`status::Toast::action_line`]) a click handed
    /// `run-shell -b` (observable for the tests).
    toast_ran: Option<String>,
    /// The pins' state file kept in step with the windows ([`crate::pins`]);
    /// None: not this sidebar's job (`--once`, tests, another server).
    pins: Option<crate::pins::Sync>,
    /// The stamps kept across a restore, by session id ([`crate::stamps`]):
    /// recorded and laid over every snapshot before the view is built.
    /// None: not this sidebar's job (tests, another server).
    stamps: Option<crate::stamps::Sync>,
    /// The `@pin_key` writes in flight.
    pin_keys: crate::pins::KeyMemo,
    /// The spaces Mack keeps open by hand ([`fold`]): re-read when the file
    /// changes, toggled by a dormant header's fold chip.
    open: fold::Store,
    /// The parents whose children this sidebar shows ([`Target::Kids`]: a
    /// click on a family chip). View state of this sidebar alone, never a
    /// tmux option: every family starts folded.
    kids_open: Vec<String>,
    /// The width mode drawn ([`Opts::mode`]): what the client's window
    /// wants, as the last read saw it ([`App::follow_mode`],
    /// [`App::probe_mode`]).
    mode: mode::Mode,
    /// The mode the `agent_strip_mode` user var last said (written or
    /// queued): it is written again only for another mode.
    mode_sent: Option<mode::Mode>,
    /// The user var still to write ([`wezterm::mode_var`]): written and
    /// flushed the moment the mode switches when [`App::mode_direct`],
    /// else by the next draw, before its frame.
    mode_out: Option<String>,
    /// The usage meters' bars are drawn as images ([`meter`]): off with
    /// `AGENT_UI_METER_IMG=0`.
    meter_img: bool,
    /// Where the last frame's meter pictures sat: (frame width, height, a
    /// cell's pixels, each picture's (row, first cell, cells)).
    #[allow(clippy::type_complexity)]
    meter_geo: Option<(u16, u16, Option<(u16, u16)>, Vec<(u16, u16, u16)>)>,
    /// The meter pictures on screen.
    meter_shown: Vec<(u16, meter::MeterImg)>,
    /// Write the user var straight to stdout as the switch happens
    /// ([`App::send_mode`]), before the rest of the refresh and the frame,
    /// so WezTerm starts resizing as early as possible. Set by `live` only:
    /// unit tests keep it queued (and off the test runner's stdout).
    mode_direct: bool,
}

/// How many dismissed toast ids a sidebar remembers at most.
const DISMISSED_MAX: usize = 8;

impl App {
    fn new(tmux: Tmux, link: WeztermLink, notices: Notices) -> App {
        let mut core = Core::new(tmux.clone());
        let (view, _) = build_view(&mut core, None, None);
        // (Unit tests keep it in memory: never Mack's own file.)
        let open = fold::Store::new(if cfg!(test) { None } else { fold::store_for(&tmux) });
        App {
            core,
            actions: Actions::new(tmux),
            link,
            view,
            shown: Frame::default(),
            arrivals: Default::default(),
            moved: Default::default(),
            shown_once: false,
            buf: None,
            force: false,
            focus_backs: 0,
            stale: false,
            last_act: None,
            last_park: None,
            parking: None,
            local: Vec::new(),
            pressed: None,
            answers: std::sync::mpsc::channel(),
            answering: 0,
            pause_poll: None,
            msg: None,
            children: Vec::new(),
            reader: input::Reader::default(),
            exe: std::env::current_exe().ok(),
            notices,
            insight_notices: Notices::default(),
            focus_notices: Notices::default(),
            focus_notice: notice::names()[1].clone(),
            watch: None,
            client_pid: None,
            gone: false,
            bar: Bar::default(),
            keys: KeyMemo::default(),
            persist: false,
            registry: None,
            repaired_at: None,
            cols: None,
            leader: false,
            width_seen: String::new(),
            cols_full_seen: String::new(),
            narrow_cols: (status::COMPACT_COLS, status::RAIL_COLS),
            keeper: Keeper::default(),
            keypoll: KeyPoll::default(),
            key_reads: 0,
            started: Instant::now(),
            dismissed: Vec::new(),
            // (Unit tests never read the real transcripts.)
            activity: if cfg!(test) { activity::Activity::new("/nonexistent".into()) } else { activity::Activity::home() },
            board: crate::insight::Board::new(
                if cfg!(test) || crate::insight::disabled() {
                    crate::insight::Insights::off()
                } else {
                    crate::insight::Insights::home()
                },
                crate::insight::files_dir(),
            )
            .with_notice(notice::insight_name()),
            insight_gen: 0,
            server_key: None,
            // (Nor the real pause state.)
            pause: if cfg!(test) { pause::Reader::new("/nonexistent".into()) } else { pause::Reader::home() },
            pause_windows: pause::Windows::default(),
            pause_phase: None,
            glow_off: false,
            pause_stamp: None,
            void: None,
            pause_ran: None,
            toast_ran: None,
            // (Turned on by `live` only, with the registry: never in tests.)
            pins: None,
            stamps: None,
            pin_keys: crate::pins::KeyMemo::default(),
            open,
            kids_open: Vec::new(),
            mode: mode::Mode::Full,
            mode_sent: None,
            mode_out: None,
            meter_img: std::env::var_os("AGENT_UI_METER_IMG").is_none_or(|v| v != "0"),
            meter_geo: None,
            meter_shown: Vec::new(),
            mode_direct: false,
        }
    }

    /// After a snapshot: what the client's current window wants (its pin,
    /// else auto), applied at once (no settle: a hop, ⌘⇧B and a PDF opening
    /// all switch on the first read that sees them; the mode shown changes
    /// nothing). Nothing without the client's row (unresolved, suspended, a
    /// failed snapshot): the mode stays.
    fn follow_mode(&mut self) {
        let Some(c) = self.link.client.as_deref().and_then(|c| self.core.snapshot.client(c)) else { return };
        let want = c.status.mode();
        self.apply_mode(want);
        self.send_mode();
    }

    /// A focus notice (a hop, ⌘⇧B, a viewer's opt-in): the client's window's
    /// mode read with ONE `display-message` ([`mode::read_command`],
    /// [`mode::probe`]) and applied at once, ahead of the notice's debounced
    /// refresh and its snapshot, which then agree and change nothing. No
    /// resolved client, a failed read, or tmux answering for another client:
    /// nothing (the refresh still follows).
    fn probe_mode(&mut self) {
        let Some(client) = self.link.client.clone() else { return };
        let Ok(o) = self.core.tmux.run(&mode::read_command(Some(&client))) else { return };
        if o.ok() {
            self.take_probe(&o.stdout, &client);
        }
    }

    /// [`App::probe_mode`]'s answer for `client` → applied (and the var
    /// sent), unless it is not an answer for that client.
    fn take_probe(&mut self, out: &str, client: &str) {
        if let Some(want) = mode::probe(out, client) {
            self.apply_mode(want);
            self.send_mode();
        }
    }

    /// A queued user var, written and flushed NOW when [`App::mode_direct`]
    /// (the live sidebar): WezTerm starts resizing while the refresh goes on
    /// (insights, activity, key stores, the registry) and before the frame,
    /// not after them. Between draws nothing of ratatui's is buffered on
    /// stdout, so this never splits a frame. A failed write is ignored: the
    /// pane is gone, and the next draw's write ends the loop.
    fn send_mode(&mut self) {
        if !self.mode_direct {
            return;
        }
        if let Some(var) = self.mode_out.take() {
            let mut out = io::stdout().lock();
            let _ = out.write_all(var.as_bytes()).and_then(|_| out.flush());
        }
    }

    /// Show `m`: drawn in full from the next frame, and the user var queued
    /// for WezTerm unless it already says `m`.
    fn apply_mode(&mut self, m: mode::Mode) {
        if self.mode != m {
            self.mode = m;
            self.force = true;
        }
        if self.mode_sent != Some(m) {
            self.mode_sent = Some(m);
            self.mode_out = Some(wezterm::mode_var(m));
        }
    }

    /// The pins' sync, once per refresh (it runs only when the windows
    /// changed, or every few seconds): pins a restore or a reopened tab lost
    /// are put back, with ONE tmux command from a thread (the next notice
    /// redraws them).
    fn sync_pins(&mut self) {
        let Some(sync) = self.pins.as_mut() else { return };
        if let Some(args) = sync.tick(&self.core.snapshot, text::now(), &crate::pins::LiveProcs) {
            let tmux = self.core.tmux.clone();
            let notice = notice::names()[0].clone();
            std::thread::spawn(move || {
                if matches!(tmux.run(&args), Ok(o) if o.ok()) {
                    crate::pins::renumber(&tmux);
                    notice::post(&notice);
                }
            });
        }
    }

    /// The live sidebar keeps every window's `@pin_key` what the pins say
    /// (1..N in pin order, no gap; a closed or unpinned pin's key gone), as
    /// it keeps the letters: ONE batched command from a thread, only what
    /// differs and is not already in flight ([`crate::pins::KeyMemo`]).
    fn store_pin_keys(&mut self) {
        if !self.persist || self.core.snapshot.windows.is_empty() {
            return;
        }
        let snap = &self.core.snapshot;
        let writes = crate::pins::key_writes(snap, &crate::pins::pin_keys(snap));
        let fresh = self.pin_keys.fresh(snap, writes, text::now());
        if let Some(args) = crate::pins::key_command(&fresh) {
            let tmux = self.core.tmux.clone();
            std::thread::spawn(move || {
                let _ = tmux.run(&args);
            });
        }
    }

    /// A middle press on an agent row or card: pin it, or unpin it
    /// ([`crate::pins::toggle`]), then redraw every sidebar.
    fn pin(&mut self, t: &Target) {
        let Target::Go { win, .. } = t else { return };
        let store = crate::pins::store_for(&self.core.tmux);
        let dir = crate::pins::claude_sessions_dir();
        let r = crate::pins::toggle(&self.core.tmux, &self.core.snapshot, win, None, text::now() as i64, store.as_deref(),
            &dir, &crate::pins::LiveProcs);
        match r {
            Ok(t) => {
                notice::post(&notice::names()[0]);
                self.say(crate::pins::said(&t));
                self.refresh();
            }
            Err(e) => self.say(format!("pin: {e}")),
        }
    }

    /// The banner's click ran `line`: watch the pause files closely for a
    /// while ([`PAUSE_POLL`]).
    fn pause_acted(&mut self, line: String) {
        self.pause_ran = Some(line);
        self.pause_poll = Some((Instant::now() + PAUSE_POLL, self.pause_phase.clone()));
    }

    /// When the pause files are due a read after a click on the banner; None
    /// once the banner moved or [`PAUSE_POLL`] is over.
    fn pause_due(&mut self, now: Instant) -> Option<Instant> {
        if self.pause_poll.as_ref().is_some_and(|(until, was)| now >= *until || self.pause_phase != *was) {
            self.pause_poll = None;
        }
        self.pause_poll.as_ref().map(|_| now + SPIN_EVERY)
    }

    /// Show `verb` on `win` from the next frame on, for `dur` at most.
    fn mark_local(&mut self, win: &str, verb: crate::view::Verb, dur: Duration, prompt: Option<String>) {
        let at = Instant::now();
        self.local.retain(|l| l.win != win);
        self.local.push(Local { win: win.into(), verb, at, until: at + dur, prompt });
        self.apply_local();
    }

    fn unmark_local(&mut self, win: &str) {
        self.local.retain(|l| l.win != win);
        self.apply_local();
    }

    /// The marks still in force, on every row of the view (a lapsed one's
    /// row goes back to its state: its spinner's ticks draw that frame).
    fn apply_local(&mut self) {
        let now = Instant::now();
        self.local.retain(|l| l.until > now);
        let local = &self.local;
        let of = |a: &mut crate::view::Agent, win: &str| a.local = local.iter().find(|l| l.win == win).map(|l| l.verb);
        for a in self.view.spaces.iter_mut().flat_map(|s| s.agents.iter_mut().chain(s.plain.iter_mut())) {
            let win = a.window_id.clone();
            of(a, &win);
        }
        for n in &mut self.view.needs {
            let win = n.target().window_id.clone();
            of(&mut n.agent, &win);
            n.via.iter_mut().for_each(|k| of(k, &win));
        }
    }

    /// What is already being done to `win`, as its row says it: by a script's
    /// own mark ([`crate::view::marked`]), else by this sidebar.
    fn marked_busy(&self, win: &str) -> Option<crate::view::Verb> {
        let mark = self.core.snapshot.rows(win).next().and_then(|w| crate::view::marked(w, text::now()));
        mark.or_else(|| self.local.iter().find(|l| l.win == win && l.until > Instant::now()).map(|l| l.verb))
    }

    /// A perm card's chip: the answer runs on a thread of its own (Codex
    /// takes up to 1.6 s: its next prompt is waited for), the card saying
    /// `allowing…` meanwhile; [`App::take_answers`] says how it went. One at
    /// a time per window. It answers only the prompt the card showed, checked
    /// again at the send, so a late one never reaches another prompt.
    fn answer(&mut self, win: &str, allow: bool, prompt: &str) {
        if self.local.iter().any(|l| l.win == win && l.prompt.is_some()) {
            return;
        }
        let (v, verb) = match allow {
            true => (crate::answer::Verdict::Allow, crate::view::Verb::Allowing),
            false => (crate::answer::Verdict::Deny, crate::view::Verb::Denying),
        };
        self.mark_local(win, verb, ANSWER_MAX, Some(prompt.into()));
        self.answering += 1;
        let (actions, snap, tx) = (self.actions.clone(), self.core.snapshot.clone(), self.answers.0.clone());
        let (win, prompt) = (win.to_string(), prompt.to_string());
        std::thread::spawn(move || {
            // (A panic still reports: an answer never in would keep the loop
            // on the spinner's ticks for good.)
            let run = std::panic::AssertUnwindSafe(|| crate::answer::answer(&actions, &snap, &win, v, Some(&prompt)));
            let r = std::panic::catch_unwind(run).unwrap_or_else(|_| Err("couldn't answer".into()));
            let _ = tx.send((win, prompt, r));
        });
    }

    /// The answers that are in: said, and a refused one's card back as it was
    /// at once. One that went out keeps its word until a snapshot shows the
    /// prompt gone ([`App::settle_answers`]), [`ANSWER_SETTLE`] at most.
    fn take_answers(&mut self) {
        while let Ok((win, prompt, r)) = self.answers.1.try_recv() {
            // (That prompt's card only: the tab may be on its next one.)
            let its = |l: &Local| l.win == win && l.prompt.as_ref() == Some(&prompt);
            self.answering = self.answering.saturating_sub(1);
            match r {
                Ok(m) => {
                    self.say(m);
                    let until = Instant::now() + ANSWER_SETTLE;
                    self.local.iter_mut().filter(|l| its(l)).for_each(|l| l.until = until);
                }
                Err(m) => {
                    self.say(m);
                    self.local.retain(|l| !its(l));
                    self.apply_local();
                }
            }
        }
    }

    /// The sidebar is closing: wait for the answers still out, `max` at most.
    /// The process ending would cut one short, before its key went or (a
    /// Codex deny) before the prompt it leaves is dealt with.
    fn finish_answers(&mut self, max: Duration) {
        let end = Instant::now() + max;
        while self.answering > 0 && self.answers.1.recv_timeout(end.saturating_duration_since(Instant::now())).is_ok() {
            self.answering -= 1;
        }
    }

    /// After a snapshot: an answered card whose prompt is gone, or another
    /// one now, says so itself.
    fn settle_answers(&mut self) {
        let view = &self.view;
        let up = |l: &Local| {
            view.needs.iter().map(crate::view::Need::target).any(|a| a.window_id == l.win && crate::answer::answerable(a) && Some(crate::answer::prompt_key(a)) == l.prompt)
        };
        self.local.retain(|l| l.prompt.is_none() || up(l));
    }

    /// Re-read the pause state (two stats; a file parsed only when it
    /// changed) against the last snapshot's windows.
    fn check_pause(&mut self) {
        self.pause_phase = self.pause.phase(&self.pause_windows);
        self.glow_off = self.pause.glow_off();
        self.pause_stamp = self.pause.stamp();
        // The pause moved on (settled otherwise, resumed, voided, a new
        // pause): the void chip's question was about the old one.
        if !self.void.as_ref().is_some_and(|v| self.void_same(v)) {
            self.void = None;
        }
    }

    /// The banner still shows the phase and the pause `v` was armed on.
    fn void_same(&self, v: &VoidArm) -> bool {
        self.pause_phase.as_ref() == Some(&v.phase) && self.pause_stamp == v.stamp
    }

    /// The void chip is armed at `now`: a first click less than
    /// [`VOID_ARM`] ago, on the phase and the pause still shown.
    fn void_armed(&self, now: Instant) -> bool {
        self.void.as_ref().is_some_and(|v| now.saturating_duration_since(v.at) < VOID_ARM && self.void_same(v))
    }

    /// When the armed chip reverts (a redraw then), while it is armed.
    fn void_due(&self, now: Instant) -> Option<Instant> {
        let v = self.void.as_ref().filter(|_| self.void_armed(now))?;
        Some(v.at + VOID_ARM + Duration::from_millis(5))
    }

    /// The bar to draw: the snapshot's, less the toasts dismissed here.
    fn shown_bar(&self) -> Bar {
        let mut bar = self.bar.clone();
        bar.toasts.retain(|t| !self.dismissed.contains(&t.id()));
        bar
    }

    /// A toast dismissed here: never drawn again in this sidebar.
    fn dismiss(&mut self, id: status::ToastId) {
        if !self.dismissed.contains(&id) {
            self.dismissed.push(id);
        }
        // Bounded however the snapshot goes (notify.sh keeps 4 records).
        let excess = self.dismissed.len().saturating_sub(DISMISSED_MAX);
        self.dismissed.drain(..excess);
    }

    /// Drop the dismissals of toasts `@toast` no longer holds: only against
    /// what the snapshot actually read (its first client row carries the
    /// global option; a failed or timed-out snapshot has none, so it forgets
    /// nothing), every record unfiltered (a client briefly unresolved must
    /// not bring a dismissed toast back).
    fn forget_gone_toasts(&mut self) {
        let Some(st) = self.core.snapshot.clients.first().map(|c| &c.status) else { return };
        let held = status::Toast::parse_all(&st.toast);
        self.dismissed.retain(|id| held.iter().any(|t| t.id() == *id));
    }

    /// When the first toast on screen expires (a redraw then, without it;
    /// the next one's deadline is that frame's).
    fn toast_due(&self, now: Instant) -> Option<Instant> {
        let left = self.shown.toast_until? as f64 / 1000.0 - text::now();
        Some(now + Duration::from_secs_f64(left.max(0.0)) + Duration::from_millis(5))
    }

    /// The spinner frame at `now`.
    fn spin_at(&self, now: Instant) -> usize {
        (now.saturating_duration_since(self.started).as_millis() / SPIN_EVERY.as_millis()) as usize
    }

    /// When the spinner next turns, if the frame on screen shows one.
    fn spin_due(&self, now: Instant) -> Option<Instant> {
        if !self.shown.spin {
            return None;
        }
        let next = self.spin_at(now) as u32 + 1;
        Some(self.started + SPIN_EVERY * next)
    }

    fn say(&mut self, text: impl Into<String>) {
        self.msg = Some((text.into(), text::now() + SAY_FOR));
    }

    /// Strip.refresh / load: reap popups, one snapshot, re-resolve the
    /// client if it went missing, then the view; then whether the client
    /// (or the tab) is gone. The key table seen starts or stops the
    /// key-table poll ([`KeyPoll::seen`]).
    ///
    /// A failed snapshot (no window and no client: tmux timed out or would
    /// not answer) changes nothing: the view, the client and the registry
    /// keep the last good one's (only the tab is looked at: alone in it, the
    /// sidebar goes), and the loop retries after [`TICK`]
    /// ([`App::stale`]). (2026-10-22: an empty one used to draw a blank
    /// frame, clear the resolved client for RESOLVE_EVERY and re-register
    /// the sidebar as clientless.)
    fn refresh(&mut self) {
        self.children.retain_mut(|c| matches!(c.try_wait(), Ok(None)));
        let snap = self.core.tmux.snapshot();
        self.stale = snap.windows.is_empty() && snap.clients.is_empty();
        if self.stale {
            // Proves nothing about the client either: gone only if its pid died.
            self.gone |= self.client_pid.is_some_and(|pid| !term::alive(pid));
            // The tab is WezTerm's, not tmux's: still check the sidebar is not
            // alone in it (resolve keeps the client over a clientless
            // snapshot). (2026-10-22: with no tmux server, every refresh was
            // stale, so a sidebar left alone in its tab never exited.)
            self.link.on_snapshot(&snap, text::now());
            if self.link.alone && !self.link.fixed {
                self.gone = true;
            }
            return;
        }
        self.core.snapshot = snap;
        self.link.on_snapshot(&self.core.snapshot, text::now());
        // The width mode first (it needs the client `on_snapshot` keeps):
        // its user var goes out before anything else this refresh does.
        self.follow_mode();
        self.bar = Bar::build(&self.core.snapshot, self.link.client.as_deref());
        self.forget_gone_toasts();
        let table = self.client_key_table();
        self.keypoll.seen(&table, Instant::now());
        // The pause banner reads the RAW window options (as the script does).
        if !self.core.snapshot.windows.is_empty() {
            self.pause_windows = pause::windows(&self.core.snapshot);
        }
        self.check_pause();
        hide_homes(&mut self.core.snapshot);
        // What is new for Mack, kept across a restore: recorded from the raw
        // stamps, then laid over them (the file written only on a change).
        if let Some(st) = self.stamps.as_mut() {
            st.tick(&mut self.core.snapshot, text::now(), &crate::pins::LiveProcs);
        }
        let keys = if self.persist { Some(&mut self.keys) } else { None };
        let (mut view, writes) = build_view(&mut self.core, self.link.client.as_deref(), keys);
        // The working agents' live activity, from their transcripts (cached;
        // a file is read only when it changed).
        self.activity.apply(&mut view);
        // Diffs, doing lines, context: the publisher's worker's last results
        // (it is handed this snapshot when idle, at most every 2 s; never
        // waited on), or the publisher's mirrored ([`crate::insight::Board`]).
        let key = self.insight_key();
        self.board.refresh(&self.core.snapshot, key.as_deref());
        self.insight_gen = self.board.generation();
        self.board.apply(&mut view);
        // Kept open by hand: the file re-read only when it changed.
        self.open.reload();
        self.open.apply(&mut view);
        self.view = view;
        self.settle_answers();
        self.apply_local();
        if !writes.is_empty() {
            crate::menu::store_keys(&self.core.tmux, writes);
        }
        self.store_pin_keys();
        self.check_registry();
        self.check_client();
        self.check_park();
        self.sync_pins();
    }

    /// Insights that landed since the view took them: into the view (no
    /// snapshot, no tmux call; the draw that follows shows them). A result
    /// lands on the worker's thread, after the refresh that asked for it,
    /// so without this it would sit unseen until the next wake.
    /// This server's insight key ([`crate::insight::board::server_key`]):
    /// its `#{start_time}` from the snapshot, its `#{socket_path}` asked
    /// once per server (one `display-message`). None when the snapshot has
    /// no start time (it failed) or tmux would not say: the board keeps the
    /// last key then.
    fn insight_key(&mut self) -> Option<String> {
        let start = crate::pins::server_of(&self.core.snapshot)?;
        if let Some((s, k)) = &self.server_key {
            if *s == start {
                return Some(k.clone());
            }
        }
        let o = self.core.tmux.run(&["display-message", "-p", "#{socket_path}"]).ok().filter(|o| o.ok())?;
        let key = crate::insight::board::server_key(&start, o.stdout.trim());
        self.server_key = Some((start, key.clone()));
        Some(key)
    }

    /// (The publisher publishes them then; a mirror reads the publisher's
    /// newer ones: one tiny read per wake.)
    fn take_insights(&mut self) {
        self.board.poll();
        let g = self.board.generation();
        if g != self.insight_gen {
            self.insight_gen = g;
            self.board.apply(&mut self.view);
        }
    }

    /// When to look for the worker's result: every [`TICK`] while it holds
    /// a snapshot (an update takes milliseconds, a first read of a long
    /// transcript a second or so); never otherwise.
    fn insights_due(&self, now: Instant) -> Option<Instant> {
        self.board.pending().then(|| now + TICK)
    }

    /// The client's key table as the last snapshot shows it ("" unknown).
    fn client_key_table(&self) -> String {
        let row = self.link.client.as_deref().and_then(|c| self.core.snapshot.client(c));
        row.map(|c| c.status.key_table.clone()).unwrap_or_default()
    }

    /// The key-table poll's read, when due: ONE `display-message` of
    /// `#{client_key_table}`; a change (back to `root`, say) refreshes once.
    fn poll_key_table(&mut self, now: Instant) {
        if self.keypoll.due().is_none_or(|d| now < d) {
            return;
        }
        self.key_reads += 1;
        let got = self.link.client.as_deref().and_then(|c| {
            let o = self.core.tmux.run(&status::key_table_command(c)).ok().filter(|o| o.ok())?;
            Some(o.stdout.trim().to_string())
        });
        if self.keypoll.read(got.as_deref(), now) == status::KeyStep::Refresh {
            self.refresh();
        }
    }

    /// The cheap check on every refresh: a registry out of step (this pid
    /// missing, a dead one listed, a count that disagrees) is repaired at
    /// once (re-registering this sidebar), at most every 2 s; and the
    /// status line's jobs run if this sidebar is the one that runs them
    /// ([`Keeper`]). Needs a client row to read the options from.
    fn check_registry(&mut self) {
        let Some(reg) = &self.registry else { return };
        let me = std::process::id() as i32;
        let Some(st) = self.core.snapshot.clients.first().map(|c| c.status.clone()) else { return };
        let now = Instant::now();
        let client = self.link.client.as_deref();
        if status::needs_repair(&st, me, &status::client_word(client), &status::is_sidebar)
            && self.repaired_at.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(2))
        {
            self.repaired_at = Some(now);
            reg.open(me, client);
        }
        let live = status::parse_pids(&st.sidebar_pids).into_iter().filter(|&p| p == me || status::is_sidebar(p)).min();
        let leader = live.is_none_or(|p| p == me);
        self.keeper.tick(&self.core.tmux, leader, now);
        self.leader = leader;
        self.width_seen = st.sidebar_width.trim().to_string();
        self.sync_width();
        self.cols_full_seen = st.sidebar_cols_full.trim().to_string();
        self.narrow_cols = status::narrow_cols(&st.sidebar_cols_compact, &st.sidebar_cols_rail);
        self.sync_cols_full();
    }

    /// The leader keeps `@sidebar_cols_full` ([`status::COLS_FULL`]) at its
    /// own columns while it shows full mode at a full width
    /// ([`status::cols_full_value`]), for tmux.conf.tmpl's hop pre-size: one
    /// `set-option`, only when tmux's value differs (start, a dragged
    /// divider, a terminal resize, a new leader, an option something
    /// unset). The same guards as [`App::sync_width`].
    fn sync_cols_full(&mut self) {
        let (Some(cols), true, true) = (self.cols, self.leader, self.registry.is_some()) else { return };
        let Some(want) = status::cols_full_value(self.mode, cols, self.narrow_cols) else { return };
        if self.cols_full_seen == want {
            return;
        }
        if matches!(self.core.tmux.run(&status::cols_full_command(&want)), Ok(o) if o.ok()) {
            self.cols_full_seen = want;
        }
    }

    /// The leader keeps `@sidebar_width` ([`status::WIDTH`]) at its own
    /// columns plus WezTerm's divider (negative when the last `wezterm cli
    /// list` put it LEFT of its client), so tmux.conf.tmpl's `@popup_x`
    /// centres popups on the whole row: one `set-option`, only when tmux's
    /// value differs (start, a resize, a repair that dropped it). Only the
    /// leader writes, so two sidebars of different widths never flip it back
    /// and forth; one shared value is the price. Never before a frame was
    /// drawn (the width is the terminal's, known from `draw`), never without
    /// a registry (`--once`, the unit tests).
    fn sync_width(&mut self) {
        let (Some(cols), true, true) = (self.cols, self.leader, self.registry.is_some()) else { return };
        let want = status::width_value(cols, self.link.left);
        if self.width_seen == want {
            return;
        }
        if matches!(self.core.tmux.run(&status::width_command(&want)), Ok(o) if o.ok()) {
            self.width_seen = want;
        }
    }

    /// A park in flight that a snapshot now shows in the stash: say so
    /// (stash.sh refuses some, a working agent or a session's last tab, and
    /// says why on the status line; then the `parking …` note just lapses).
    /// A one-pane agent tab is parked by closing it into a stashed entry
    /// (`closed-tabs.sh close --pin`): its window is gone and an entry was
    /// stashed since the park was asked for.
    ///
    /// The row itself: `parking…` on this sidebar's word ([`PARK_ACK`]) until
    /// the script's own mark is in, then on that mark. The tab still there
    /// with that mark cleared is a refusal: the row is its state again, and
    /// the `parking …` note goes.
    fn check_park(&mut self) {
        let Some(p) = self.parking.clone() else { return };
        let row = self.core.snapshot.rows(&p.win).next();
        let stashed = || {
            row.is_none() && self.core.stashed.cached().iter().any(|e| e.stashed_ts.is_some_and(|t| t as f64 >= p.asked - 1.0))
        };
        if self.core.snapshot.row_in(&p.win, HOLD).is_some() || stashed() {
            self.parking = None;
            self.unmark_local(&p.win);
            self.say(format!("parked {}", p.label));
        } else if row.is_some_and(|w| crate::view::marked(w, text::now()).is_some()) {
            self.parking = Some(Parking { marked: true, ..p.clone() });
            self.unmark_local(&p.win);
        } else if p.marked && row.is_some() {
            self.parking = None;
            let note = [format!("parking {}…", p.label), already(crate::view::Verb::Parking)];
            self.msg = self.msg.take().filter(|(m, _)| !note.contains(m));
        } else if text::now() > p.until {
            self.parking = None;
        }
    }

    /// `t`'s row says `parking…` from the next frame on, before anything is
    /// run; false (and nothing shown) for a tab [`App::park`] refuses itself.
    fn mark_park(&mut self, t: &Target) -> bool {
        let Target::Go { win, session } = t else { return false };
        let ok = |w: &crate::tmux::Window| w.session != HOLD && !w.is_pending() && crate::actions::park_refusal(w, "park").is_ok();
        if self.marked_busy(win).is_some() || !self.core.snapshot.row_in(win, session).is_some_and(ok) {
            return false;
        }
        self.mark_local(win, crate::view::Verb::Parking, PARK_ACK, None);
        true
    }

    /// A right-click on an agent row or NEEDS YOU card: park that window
    /// (`stash.sh stash <win>`, which records @stash_origin, so unparking
    /// puts it back in its space). The move fires tmux's window-unlinked
    /// hook, whose agent-state notice redraws every sidebar at once. A tab
    /// already being parked, closed, ... (`marked`: not by this very press,
    /// [`App::mark_park`]) is left to that, and says so.
    fn park(&mut self, t: &Target, marked: bool) {
        let Target::Go { win, session } = t else { return };
        // A pending space's claude has no space to come back to: nothing.
        if self.core.snapshot.row_in(win, session).is_some_and(crate::tmux::Window::is_pending) {
            return;
        }
        self.last_park = Some((win.clone(), session.clone()));
        if let Some(v) = self.marked_busy(win).filter(|_| !marked) {
            self.say(already(v));
            return;
        }
        match self.actions.park(&self.core.snapshot, win, session) {
            Ok(m) => {
                let label = self.core.snapshot.row_in(win, session).map(|w| w.label.clone()).unwrap_or_default();
                let asked = text::now();
                self.parking = Some(Parking { win: win.clone(), label, asked, until: asked + PARK_WATCH, marked: false });
                self.say(m);
            }
            Err(m) => {
                self.unmark_local(win);
                self.say(m);
            }
        }
    }

    /// Track the client process: watch the pid a snapshot shows (its exit
    /// ends the loop, NOTE_EXIT); a pid already dead means it is gone. A
    /// client missing from the snapshot is NOT proof: tmux 3.7 leaves
    /// suspended (prefix C-z) and locked clients out of list-clients, so
    /// only a dead pid counts then. A client never seen (a fake `--client`,
    /// none yet) is never gone. Unresolved and alone in the tab: gone too.
    fn check_client(&mut self) {
        if self.link.alone && !self.link.fixed {
            self.gone = true;
            return;
        }
        let row = self.link.client.as_deref().and_then(|c| self.core.snapshot.client(c));
        match row.and_then(|c| c.pid) {
            Some(pid) if self.watch.as_ref().map(|w| w.pid) != Some(pid) => {
                self.client_pid = Some(pid);
                self.watch = term::ProcWatch::new(pid);
                if self.watch.is_none() && !term::alive(pid) {
                    self.gone = true;
                }
            }
            Some(_) => {}
            // Not listed (suspended, locked, or gone): gone only if dead.
            None => self.gone |= self.client_pid.is_some_and(|pid| !term::alive(pid)),
        }
    }

    fn focus_back(&mut self, data: &[u8]) {
        self.focus_backs += 1;
        if let Some(m) = self.link.focus_back(data, &self.core.snapshot, text::now()) {
            self.say(m);
        }
    }

    /// The agent row or card drawn at cell (x, y) as its whole-row
    /// [`Target::Go`]: on its diff badge or an answer chip (a left-click's
    /// own target) too, so a right or middle press there still parks or
    /// pins the card; on a family chip or a strip's `↳`, the PARENT
    /// ([`nav_at`]). Never a shell row or a space (its other answers).
    fn card_at(&self, x: u16, y: u16) -> Option<Target> {
        card_of(&self.core.snapshot, nav_at(&self.shown, x, y)?)
    }

    /// Strip.handle, events in order. Any press (modifiers too, not the
    /// wheel) hands focus back; only a plain left press acts, the last one
    /// in the read winning. Option-V (ESC v: the view, inbox ↔ by space)
    /// and Option-Shift-V (ESC V: the scope) are the keys the sidebar keeps.
    /// They are never forwarded, but focus still goes back; they act after
    /// that, in the order typed, so their message is the one shown.
    ///
    /// `show` draws a frame: called once, before anything that can block (the
    /// focus hand-back, a tmux call, a popup), with the press on screen
    /// ([`App::pressed`], or a right-clicked row's `parking…`).
    fn handle_with(&mut self, data: &[u8], show: &mut dyn FnMut(&mut App)) {
        let mut inp = self.reader.feed(data);
        let (stray, toggles) = take_scope_keys(&inp.stray);
        inp.stray = stray;
        let mut focus = !toggles.is_empty() || !inp.stray.is_empty();
        let mut act = None;
        let mut park = None;
        let mut pin = None;
        let mut unsettled = false;
        for m in &inp.mice {
            if m.b & 64 != 0 || m.b & 32 != 0 || !m.press {
                continue; // the wheel, motion, releases: nothing
            }
            focus = true;
            let (x, y) = (m.x.saturating_sub(1), m.y.saturating_sub(1));
            let t = self.shown.target(x, y).cloned();
            let now = Instant::now();
            // A row that only just moved under the pointer (the jump, the
            // park and the pin alike): the press was most likely aimed at
            // what was there before.
            // (The second click of a double on an answer chip: the card has
            // taken the chip's cells meanwhile, and must not be gone to.)
            let answered = |t: &Target| {
                let win = if let Target::Go { win, .. } | Target::Answer { win, .. } = t { win } else { return false };
                self.local.iter().any(|l| l.win == *win && l.prompt.is_some() && l.at.elapsed() < crate::answer::SETTLE)
            };
            let moved = |t: &Option<Target>| t.as_ref().is_some_and(|t| navigates(t) && self.moved_here(x, y, t, now));
            match m.b {
                0 if t.as_ref().is_some_and(answered) => {}
                // A chip that only just arrived under the pointer: the click
                // was most likely aimed at what was there before.
                // (A diff badge too: it opens a popup.)
                0 if t.as_ref().is_some_and(|t| self.guarded_here(t) && !self.arrivals.settled((x, y), t, now)) => {
                    (act, unsettled) = (None, true);
                }
                0 if moved(&t) => (act, unsettled) = (None, true),
                // (An earlier refused press in this read keeps its word.)
                0 => act = t.map(|t| (t, y)),
                // A plain right press (SGR button 2; WezTerm has no right-click
                // binding of its own, so it reaches a mouse-reporting pane):
                // park, on an agent row or card only (its diff badge too).
                // A plain middle press (SGR button 1): pin or unpin, on an
                // agent row or card only.
                1 | 2 => {
                    // (The moved guard on what the cell resolves to, an
                    // asking kept card's question included; then its card.)
                    // (Only a press that would act on a card: a header's
                    // or a shell's does nothing, moved or not.)
                    let card = self.card_at(x, y);
                    let card = if card.is_some() && moved(&nav_at(&self.shown, x, y)) {
                        unsettled = true;
                        None
                    } else {
                        card
                    };
                    if m.b == 2 {
                        park = card;
                    } else {
                        pin = card.map(|t| (t, y));
                    }
                }
                _ => {} // a modifier held: focus only
            }
        }
        let parks = park.as_ref().is_some_and(|t| self.mark_park(t));
        self.pressed = act.clone().filter(|(t, _)| presses(t)).or_else(|| pin.clone());
        if parks || self.pressed.is_some() {
            show(self);
        }
        if focus {
            self.focus_back(&inp.stray);
        }
        if unsettled {
            self.say("that card just moved · click again");
        }
        if let Some((t, _)) = act {
            self.click(t);
        }
        if let Some(t) = park {
            self.park(&t, parks);
        }
        if let Some((t, _)) = pin {
            self.pin(&t);
        }
        for k in toggles {
            if k == b'v' {
                self.toggle_view();
            } else {
                self.toggle_scope();
            }
        }
        self.pressed = None;
    }

    /// Option-V: flip the body's view (inbox ↔ by space) and persist it
    /// (`set-option -g @sidebar_view`, as scripts/sidebar-view.sh does for
    /// tmux's own M-v), so every sidebar shows the same (the focus notice
    /// wakes the others); then redraw from a fresh snapshot (which reads it
    /// back). A failed set keeps the old view and says so.
    fn toggle_view(&mut self) {
        use crate::bands::View;
        let new = if self.view.view == View::Inbox { View::Spaces } else { View::Inbox };
        match self.core.tmux.run(&["set-option", "-g", VIEW_OPTION, new.name()]) {
            Ok(o) if o.ok() => {
                notice::post(&self.focus_notice);
                self.say(if new == View::Inbox { "showing the inbox" } else { "showing each space" });
                self.refresh();
            }
            _ => self.say(format!("couldn't set {VIEW_OPTION}")),
        }
    }

    /// Strip.toggle_scope: flip the scope and persist it (`set-option -g
    /// @strip_scope`), so it survives CMD+B and is the same in every
    /// sidebar (the focus notice wakes the others); then redraw from a fresh
    /// snapshot (which reads it back). A failed set keeps the old scope and
    /// says so.
    fn toggle_scope(&mut self) {
        let new = self.view.scope.flipped();
        match self.core.tmux.run(&["set-option", "-g", SCOPE_OPTION, new]) {
            Ok(o) if o.ok() => {
                notice::post(&self.focus_notice);
                self.say(match new {
                    "space" => "showing this space",
                    "active" => "showing the active spaces",
                    _ => "showing every space",
                });
                self.refresh();
            }
            _ => self.say(format!("couldn't set {SCOPE_OPTION}")),
        }
    }

    /// A dormant header's fold chip ([`Target::Fold`]): keep that space open
    /// by hand, or let it fold again ([`fold::Store::toggle`], kept by name
    /// across a restore); then every sidebar redraws (the focus notice).
    fn toggle_fold(&mut self, name: &str) {
        match self.open.toggle(name, text::now() as i64) {
            Ok(open) => {
                notice::post(&self.focus_notice);
                self.say(if open { format!("keeping {name} open") } else { format!("{name} folds when quiet") });
                self.open.apply(&mut self.view);
            }
            Err(e) => self.say(format!("couldn't keep {name} open: {e}")),
        }
    }

    /// The client's width in columns (a popup's `-w`, [`popup_width`]);
    /// None when tmux does not say.
    fn client_cols(&self, client: &str) -> Option<u16> {
        self.core
            .tmux
            .run(&["display-message", "-p", "-c", client, "#{client_width}"])
            .ok()
            .filter(|o| o.ok())
            .and_then(|o| o.stdout.trim().parse::<u16>().ok())
    }

    /// Strip.click: act on a target, then refresh at once after a move so
    /// the highlight follows it.
    fn click(&mut self, t: Target) {
        self.last_act = Some(t.clone());
        if t == Target::Restart {
            let m = self.actions.restart_watcher();
            self.say(m);
            return;
        }
        if t == Target::Scope {
            self.toggle_scope();
            return;
        }
        if t == Target::View {
            self.toggle_view();
            return;
        }
        if let Target::Fold(name) = &t {
            self.toggle_fold(name);
            return;
        }
        if let Target::Kids(win) = &t {
            // A family chip: show or fold that parent's children here (the
            // next draw lays them out; no tmux call, no other sidebar).
            match self.kids_open.iter().position(|w| w == win) {
                Some(k) => {
                    self.kids_open.remove(k);
                }
                None => self.kids_open.push(win.clone()),
            }
            return;
        }
        if let Target::Toast(id) = t {
            // A toast with an action (`notify.sh -a`): run it on this
            // sidebar's client (run-shell -b, silenced), then dismiss it as
            // any toast. Here only: the other sidebars keep showing it.
            let line = self.bar.toasts.iter().find(|x| x.id() == id).and_then(|x| x.action_line(self.link.client.as_deref()));
            if let Some(line) = line {
                let _ = self.core.tmux.run(&status::run_command(std::slice::from_ref(&line)));
                self.toast_ran = Some(line);
            }
            self.dismiss(id);
            return;
        }
        if let Target::Answer { win, allow, prompt, .. } = &t {
            // A perm card's chip: answer the prompt it showed, where it is
            // (no move). answer() discharges the window itself
            // (clear-current), whose state notice redraws the card away.
            self.answer(win, *allow, prompt);
            return;
        }
        if let Target::LimitResume(win) = &t {
            // A lifted rate-limited card's chip: `agent-pause.py
            // limit-resume <win>`, that agent alone (never the pause key's
            // resume), re-checked against the window as it is now.
            let r = self.actions.limit_resume(&self.core.snapshot, win, crate::text::now());
            self.say(r.unwrap_or_else(|e| e));
            return;
        }
        let Some(client) = self.link.client.clone() else {
            self.say("no tmux client");
            return;
        };
        if let Target::Diff(win) = &t {
            // A card's diff badge: that agent's diff popup, on this client,
            // told where this sidebar left the files it counted. Nothing at
            // all when it cannot start or fails (no stdio, no message).
            // (Never from the unit tests: their binary is the test harness.)
            let exe = if cfg!(test) { None } else { self.exe.as_deref() };
            let files = self.board.files_of(win);
            let cmd = diff_command(&self.core.tmux, Some(&client), exe, win).map(|mut c| {
                match files {
                    Some(f) => c.env("AGENT_UI_DIFF_FILES", f),
                    None => c.env_remove("AGENT_UI_DIFF_FILES"),
                };
                c
            });
            if let Some(Ok(child)) = cmd.map(proc::spawn_detached) {
                self.children.push(child);
            }
            return;
        }
        // (A pause's held row may name the master, which is no row of the
        // snapshot: its own way there.)
        let master = self.core.snapshot.master.as_ref().map(|w| w.id.clone());
        let t = match t {
            Target::Held { win, .. } if Some(&win) == master.as_ref() => Target::Master,
            t => t,
        };
        let snap = &self.core.snapshot;
        let moved = match t {
            Target::Go { win, session } | Target::Shell { win, session } | Target::Held { win, session } => {
                self.actions.go(snap, &client, &win, &session).map(|_| true)
            }
            Target::Session(s) => self.actions.goto_session(snap, &client, &s).map(|_| true),
            // A popup: the client stays where it is.
            Target::Pending(win) => self.actions.open_pending(snap, &client, &win).map(|_| false),
            // An asking KEPT card: kept.sh's "Still need …?" menu on this
            // client (it stays where it is).
            Target::Kept(win) => {
                self.actions.kept_menu(&client, &win);
                Ok(false)
            }
            Target::Next => self.actions.next(&client).map(|_| true),
            Target::Back => self.actions.back(&client).map(|_| true),
            // The menu is this binary's (the Python popup it fell back to is
            // gone): none without its path.
            Target::Menu(tab) => match self.exe.clone() {
                Some(exe) => {
                    let cmd = menu_command(&self.core.tmux, &client, &exe, tab, &popup_width(self.client_cols(&client)));
                    match proc::spawn_detached(cmd) {
                        Ok(child) => {
                            self.children.push(child);
                            Ok(false)
                        }
                        Err(e) => Err(format!("menu failed: {e}")),
                    }
                }
                None => Err("menu: no agent-ui binary".into()),
            },
            // PARKED's `⌃S ? keys` hint: the keybind help, exactly prefix
            // ?'s popup ([`crate::keys::popup_command`]: its size and place,
            // this binary's `keys --client <client>`), on this client.
            // Nothing else draws the help, so none without this binary's
            // path. (Never from the unit tests: their binary is the test
            // harness.)
            Target::Keys => {
                let exe = if cfg!(test) { None } else { self.exe.clone() };
                let cols = self.client_cols(&client);
                match exe.map(|exe| proc::spawn_detached(crate::keys::popup_command(&self.core.tmux, &client, &exe, cols))) {
                    Some(Ok(child)) => {
                        self.children.push(child);
                        Ok(false)
                    }
                    Some(Err(e)) => Err(format!("keys failed: {e}")),
                    None => Err("keys: no agent-ui binary".into()),
                }
            }
            Target::Stash => match proc::spawn_detached(stash_command(&self.core.tmux, &client, &self.actions.scripts)) {
                Ok(child) => {
                    self.children.push(child);
                    Ok(false)
                }
                Err(e) => Err(format!("stash failed: {e}")),
            },
            Target::Master => match proc::spawn_detached(master_command(&self.core.tmux, &client, &self.actions.scripts)) {
                Ok(child) => {
                    self.children.push(child);
                    // (A start takes seconds; going there shows by itself.)
                    if master.is_none() {
                        self.say("starting master…");
                    }
                    Ok(false)
                }
                Err(e) => Err(format!("master failed: {e}")),
            },
            Target::Restore => match proc::spawn_detached(restore_command(&self.core.tmux, &client, &self.actions.scripts)) {
                Ok(child) => {
                    self.children.push(child);
                    Ok(false)
                }
                Err(e) => Err(format!("restore failed: {e}")),
            },
            Target::Resume => {
                // prefix P's resume half alone (run-shell -b, as its
                // binding): its popup on this client. `resume` does nothing
                // when nothing is saved, so a stale banner never pauses.
                self.void = None;
                self.pause_acted(self.actions.resume_paused(&client));
                self.say("resuming the paused agents…");
                Ok(false)
            }
            // The void chip, armed and still armed (not reverted, the same
            // phase and pause), past its floor: `agent-pause.py void
            // <client>`, run as the resume.
            Target::VoidArmed if self.void_armed(Instant::now()) => {
                if self.void.as_ref().is_some_and(|v| v.at.elapsed() < VOID_FLOOR) {
                    // Too soon after the first click: ignored, still armed.
                    return;
                }
                self.void = None;
                self.pause_acted(self.actions.void_paused(&client));
                self.say("voiding the pause…");
                Ok(false)
            }
            // A first click (or one on a chip that has just reverted): arm
            // it, from now (the floor again); the next frame asks "void?
            // click again".
            Target::Void | Target::VoidArmed => {
                let stamp = self.pause_stamp.clone();
                self.void = self.pause_phase.clone().filter(pause::Phase::clickable).map(|phase| VoidArm { at: Instant::now(), phase, stamp });
                Ok(false)
            }
            Target::Restart | Target::Scope | Target::View | Target::Fold(_) | Target::Toast(_) | Target::Answer { .. } | Target::Diff(_)
            | Target::LimitResume(_) | Target::Kids(_) => {
                Ok(false)
            }
        };
        match moved {
            Ok(true) => self.refresh(),
            Ok(false) => {}
            Err(m) => self.say(m),
        }
    }

    /// The safety-net poll interval ([`TICK`] / [`FALLBACK`]).
    ///
    /// After a failed snapshot ([`App::stale`]) the fast tick, so the
    /// sidebar catches up as soon as tmux answers again. While a tab is
    /// `starting…` (30 s at most), [`STARTING_TICK`].
    fn cadence(&self) -> Duration {
        if self.notices.fd().is_none() || self.stale {
            TICK
        } else if self.view.agents().any(|a| a.starting(text::now())) {
            STARTING_TICK
        } else {
            FALLBACK
        }
    }

    /// When the footer message expires (a redraw then), if one is showing.
    fn msg_left(&self) -> Option<Duration> {
        let left = self.msg.as_ref()?.1 - text::now();
        (left > 0.0).then(|| Duration::from_secs_f64(left))
    }

    /// Lay out and draw, unless the rendered buffer is what is on screen.
    fn draw(&mut self, term: &mut Terminal<CrosstermBackend<Stdout>>) -> io::Result<()> {
        // A new width mode not written yet ([`App::send_mode`] writes it as
        // it switches, live): WezTerm hears it first (it resizes the split;
        // the SIGWINCH that follows redraws at the new width).
        if let Some(var) = self.mode_out.take() {
            let b = term.backend_mut();
            b.write_all(var.as_bytes())?;
            io::Write::flush(b)?;
        }
        let size = term.size()?;
        // The first frame, or a resize: the popups' offset follows, after
        // this frame (its tmux call never delays the redraw at a new width).
        let resized = self.cols != Some(size.width);
        self.cols = Some(size.width);
        let drawn = self.paint(term, size.width, size.height);
        if resized {
            self.sync_width();
            self.sync_cols_full();
        }
        drawn
    }

    /// [`App::draw`]'s frame at `width` x `height`, unless the rendered
    /// buffer is what is on screen.
    fn paint(&mut self, term: &mut Terminal<CrosstermBackend<Stdout>>, width: u16, height: u16) -> io::Result<()> {
        let now = text::now();
        self.apply_local();
        let msg = self.msg.as_ref().filter(|(_, until)| *until > now).map(|(m, _)| m.clone());
        let spin = self.spin_at(Instant::now());
        // A cell's pixels, for the meters' pictures: the full sidebar only,
        // and only while the terminal says its pixel size.
        let cell = (self.mode == mode::Mode::Full && self.meter_img).then(cell_px).flatten();
        // Ages at this frame's clock (no tmux call), so a spinner frame
        // between snapshots never shows a stale one.
        let opts = Opts {
            msg,
            bar: self.shown_bar(),
            spin,
            now: Some(now),
            pause: self.pause_phase.clone(),
            void_armed: self.void_armed(Instant::now()),
            glow_off: self.glow_off,
            kids_open: self.kids_open.clone(),
            mode: self.mode,
            meter_img: cell.is_some(),
        };
        let frame = layout(&self.view, width, height, &opts);
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        layout::paint(&frame, &mut buf);
        if let Some((t, y)) = &self.pressed {
            layout::press(&frame, &mut buf, t, *y);
        }
        // The meters' pictures ([`meter`]): where they sit (the frame's
        // size and the cell's pixels with it) and what they show. Moved,
        // gone or new: the old pictures' cells are written again (from the
        // buffer on screen) before the diff, since the blank cells under a
        // picture never change and so would keep it; then every picture is
        // emitted at its new place. A new frame size clears the whole
        // screen instead. Only what one shows changed: it is drawn again
        // over itself.
        let imgs = meter::placements(&frame);
        let place: Vec<(u16, u16, u16)> = imgs.iter().map(|(y, m)| (*y, m.x, m.cells)).collect();
        let geo = (width, height, cell, place);
        let moved = self.meter_geo.as_ref() != Some(&geo);
        let old = self.meter_geo.take().filter(|_| moved).map(|g| (g.0, g.1, g.3)).unwrap_or_default();
        let stale = moved || self.meter_shown != imgs;
        self.meter_geo = Some(geo);
        let (cw, ch) = cell.unwrap_or((0, 0));
        let mut wiped = false;
        if !self.force && !old.2.is_empty() {
            match self.buf.as_ref().filter(|b| (old.0, old.1) == (width, height) && b.area == buf.area) {
                Some(on_screen) => {
                    ratatui::backend::Backend::draw(term.backend_mut(), picture_cells(on_screen, &old.2).into_iter())?;
                    wiped = true;
                }
                // (Another size: the whole screen is redrawn.)
                None => self.force = true,
            }
        }
        if !self.force && self.buf.as_ref() == Some(&buf) {
            if stale {
                meter::emit(term.backend_mut(), &imgs, cw, ch)?;
                self.meter_shown = imgs;
            }
            if wiped {
                io::Write::flush(term.backend_mut())?;
            }
            self.show(frame, Instant::now());
            return Ok(());
        }
        let cleared = std::mem::take(&mut self.force);
        if cleared {
            // A full clear WITHOUT asking the terminal where its cursor is:
            // `Terminal::clear` sends a cursor-position query (DSR) and
            // reads the answer through crossterm, which swallows any click or
            // key that arrives with it (the sidebar reads fd 0 itself) and
            // ends the sidebar if no answer comes in 2 s. `resize` to the
            // terminal's own size clears the screen and resets ratatui's
            // back buffer (the next draw writes every cell), no query.
            let size = term.size()?;
            term.resize(Rect::new(0, 0, size.width, size.height))?;
        }
        term.draw(|f| {
            if f.area() == buf.area {
                f.buffer_mut().clone_from(&buf);
            } else {
                layout::paint(&frame, f.buffer_mut());
            }
        })?;
        if stale || cleared {
            meter::emit(term.backend_mut(), &imgs, cw, ch)?;
            self.meter_shown = imgs;
        }
        self.buf = Some(buf);
        self.show(frame, Instant::now());
        Ok(())
    }

    /// `frame` is on screen as of `now`: clicks resolve against it, and the
    /// guarded targets' arrival times carry over where they stayed put.
    fn show(&mut self, frame: Frame, now: Instant) {
        let cells = guarded_cells(&frame, |t| self.guarded_here(t));
        self.arrivals.update(cells, now);
        // (The first frame's rows arrived under no pointer: settled.)
        let at = if self.shown_once { now } else { now.checked_sub(crate::answer::SETTLE).unwrap_or(now) };
        // (A row under the message keeps its cells' times: it never moved.)
        let kept = frame.said.and_then(|y| u16::try_from(y).ok());
        self.moved.update(&frame, at, kept);
        self.shown_once = true;
        self.shown = frame;
    }

    /// Cell (x, y) of the frame on screen has resolved to the row target `t`
    /// ([`nav_at`]) for less than [`crate::answer::SETTLE`] ([`App::moved`]):
    /// whatever sat there a moment ago, a press there was likely aimed at
    /// it. Never before a frame went through [`App::show`].
    fn moved_here(&self, x: u16, y: u16, t: &Target, now: Instant) -> bool {
        self.shown_once && !self.moved.settled((x, y), t, now)
    }

    /// [`guarded`], plus a toast card with a click action (`notify.sh -a`):
    /// it runs something (a popup), and a toast lands over the top of the
    /// sidebar unannounced, right where a click may be on its way. A toast
    /// that only dismisses stays unguarded.
    fn guarded_here(&self, t: &Target) -> bool {
        guarded(t) || matches!(t, Target::Toast(id) if self.bar.toasts.iter().any(|x| x.id() == *id && x.action.is_some()))
    }

    /// agent-roster.py `main`'s loop: wait for input, a notice, the client's
    /// exit, a signal or the timer; handle input against the frame on screen
    /// BEFORE drawing a new one.
    fn run(&mut self, term: &mut Terminal<CrosstermBackend<Stdout>>, sig: &term::Signals) -> io::Result<()> {
        self.refresh();
        let mut next = Instant::now() + self.cadence();
        // A notice-driven refresh, due DEBOUNCE after the first notice of a burst.
        let mut due: Option<Instant> = None;
        // The width mode was probed for the focus notices since the last
        // refresh ([`App::probe_mode`]): a burst of them costs ONE probe. Its
        // own flag, not `due`: an agent-state notice just before a hop must
        // not cost the hop its probe.
        let mut probed = false;
        self.draw(term)?;
        loop {
            if self.gone {
                return Ok(());
            }
            let now = Instant::now();
            let mut wake = next.min(due.unwrap_or(next));
            if let Some(left) = self.msg_left() {
                wake = wake.min(now + left + Duration::from_millis(5));
            }
            // Only while the client is in a key table other than root.
            if let Some(k) = self.keypoll.due() {
                wake = wake.min(k);
            }
            // Only while a spinner is on screen: its next frame.
            if let Some(s) = self.spin_due(now) {
                wake = wake.min(s);
            }
            // Only while a toast is on screen: its expiry.
            if let Some(t) = self.toast_due(now) {
                wake = wake.min(t);
            }
            // Only while the void chip is armed: when it reverts.
            if let Some(v) = self.void_due(now) {
                wake = wake.min(v);
            }
            // Only while the insight worker holds a snapshot: its result.
            if let Some(i) = self.insights_due(now) {
                wake = wake.min(i);
            }
            // Only while an answer is out, or the banner was just clicked.
            if self.answering > 0 {
                wake = wake.min(now + SPIN_EVERY);
            }
            if let Some(p) = self.pause_due(now) {
                wake = wake.min(p);
            }
            let fds = [
                self.notices.fd(),
                self.watch.as_ref().map(term::ProcWatch::fd),
                self.insight_notices.fd(),
                self.focus_notices.fd(),
            ];
            let (has_input, [noticed, exited, insight, focused]) = sig.wait(0, fds, wake.saturating_duration_since(now))?;
            let fired = sig.take();
            if fired.exit || exited {
                // CMD+B's kill-pane, or the tmux client next to us exited.
                return Ok(());
            }
            self.force |= fired.resize;
            if noticed && self.notices.drain() > 0 {
                due.get_or_insert(Instant::now() + notice::DEBOUNCE);
            }
            if focused && self.focus_notices.drain() > 0 {
                // Where Mack is moved: the width mode at once (one small
                // read), the rest with the debounced refresh. Once per
                // burst: the refresh it schedules reads anything later.
                if !probed {
                    probed = true;
                    self.probe_mode();
                }
                due.get_or_insert(Instant::now() + notice::DEBOUNCE);
            }
            // (The publisher's new result: read below, take_insights, with
            // no snapshot.)
            if insight {
                self.insight_notices.drain();
            }
            if has_input {
                let Some(mut data) = term::read_stdin()? else { return Ok(()) };
                // A read that ended inside a report waits ESC_WAIT for the rest.
                for _ in 0..8 {
                    if !input::incomplete(&data) || !term::readable(0, ESC_WAIT)? {
                        break;
                    }
                    match term::read_stdin()? {
                        Some(more) => data.extend(more),
                        None => return Ok(()),
                    }
                }
                // (A failed draw fails again below, and ends the loop there.)
                self.handle_with(&data, &mut |a| {
                    let _ = a.draw(term);
                });
            }
            self.take_answers();
            let now = Instant::now();
            if now >= next || due.is_some_and(|d| now >= d) {
                self.refresh();
                due = None;
                probed = false;
                next = Instant::now() + self.cadence();
            } else {
                self.poll_key_table(now);
                // A press in flight lands only in its files (the script
                // posts no notice per delivery): re-stat them on the
                // spinner's ticks until it is done. (So does a click on the
                // banner: [`App::pause_due`].)
                if self.pause_poll.is_some() || self.pause_phase.as_ref().is_some_and(pause::Phase::in_flight) {
                    self.check_pause();
                }
                self.take_insights();
            }
            if self.gone {
                return Ok(());
            }
            // Input that arrived meanwhile was aimed at the frame on screen.
            if term::readable(0, Duration::ZERO)? {
                continue;
            }
            self.draw(term)?;
        }
    }
}

/// This sidebar's place in the registry: listed (`@sidebar_open` up, the
/// status line hidden) on creation, unlisted (and the status line back once
/// no sidebar is open) on drop.
struct Open {
    reg: Registry,
    me: i32,
}

impl Open {
    /// `client`: the pinned one (`--client`), if any; a found one is
    /// recorded on the first refresh that sees it.
    fn new(reg: Registry, client: Option<&str>) -> Open {
        let me = std::process::id() as i32;
        reg.open(me, client);
        Open { reg, me }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.reg.close(self.me);
    }
}

/// Set up the terminal, run, and restore it whatever happened. Errors once
/// running (the pane is gone: EIO, EPIPE) end it quietly, like the Python.
fn live(tmux: Tmux, args: &[String]) -> io::Result<()> {
    let link = WeztermLink::new(
        wezterm::wezterm_exe(arg_after(args, "--wezterm")),
        arg_after(args, "--client").map(String::from),
        arg_after(args, "--tmux-pane").map(String::from),
        std::env::var("WEZTERM_PANE").ok().filter(|s| !s.is_empty()),
    );
    // The agent-state and focus notices on fds of their own: a focus notice
    // also probes the width mode at once ([`App::probe_mode`]).
    let [state_name, focus_name] = notice::names();
    let mut app = App::new(tmux.clone(), link, Notices::register(&[state_name]));
    app.focus_notices = Notices::register(&[focus_name]);
    app.insight_notices = Notices::register(&[notice::insight_name()]);
    app.persist = true;
    app.pins = crate::pins::Sync::for_tmux(&tmux);
    app.stamps = crate::stamps::Sync::for_tmux(&tmux);
    let sig = term::Signals::install()?;
    // In the registry (status line hidden) from here until every exit path
    // drops the guard: a normal return, the never-alone exit, SIGHUP/SIGTERM
    // (the loop returns), an error, or a panic unwinding.
    let open = Open::new(Registry::new(&tmux), arg_after(args, "--client"));
    app.registry = Some(Registry::new(&tmux));
    let mut out = io::stdout();
    out.write_all(wezterm::strip_marker().as_bytes())?;
    // The width mode it starts in (full), once: from here the user var is
    // written only when the mode changes ([`App::apply_mode`]).
    out.write_all(wezterm::mode_var(app.mode).as_bytes())?;
    app.mode_sent = Some(app.mode);
    app.mode_direct = true;
    out.flush()?;
    crossterm::terminal::enable_raw_mode()?;
    let ran = (|| -> io::Result<()> {
        write!(out, "\x1b[?1049h\x1b[?25l\x1b[2J{MOUSE_ON}")?;
        out.flush()?;
        let mut term = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        app.run(&mut term, &sig)
    })();
    let _ = write!(out, "{MOUSE_OFF}\x1b[0m\x1b[?25h\x1b[?1049l");
    let _ = out.flush();
    let _ = crossterm::terminal::disable_raw_mode();
    let _ = ran; // the pane went away: nothing left to report to
    // Every way out of the loop comes by here, off the registry and the
    // screen first.
    drop(open);
    app.finish_answers(ANSWER_GRACE);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmux::tests::row;

    fn args(c: &Command) -> Vec<String> {
        c.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    /// A meter picture that moved or went is wiped by writing its old cells
    /// again, as the screen holds them (no clear, no cursor query): written
    /// through the backend, they land at their own positions with their
    /// own content, and cells past the buffer are skipped.
    #[test]
    fn old_picture_cells_are_written_again() {
        let mut on_screen = Buffer::empty(Rect::new(0, 0, 10, 4));
        on_screen[(3, 1)].set_symbol("a");
        let cells = picture_cells(&on_screen, &[(1, 2, 3), (3, 8, 5)]);
        let at: Vec<(u16, u16, &str)> = cells.iter().map(|(x, y, c)| (*x, *y, c.symbol())).collect();
        assert_eq!(at, [(2, 1, " "), (3, 1, "a"), (4, 1, " "), (8, 3, " "), (9, 3, " ")]);
        let mut bytes = Vec::<u8>::new();
        ratatui::backend::Backend::draw(&mut CrosstermBackend::new(&mut bytes), cells.into_iter()).unwrap();
        let out = String::from_utf8(bytes).unwrap();
        // (crossterm's MoveTo is 1-based: row 2, column 3; then row 4, column 9.)
        assert!(out.starts_with("\x1b[2;3H") && out.contains(" a ") && out.contains("\x1b[4;9H  "), "{out:?}");
        assert!(!out.contains("\x1b[6n") && !out.contains("\x1b[2J"));
    }

    #[test]
    fn menu_popup_argv() {
        let t = Tmux::with_socket(Some(Socket::Name("priv".into())));
        assert_eq!((popup_width(Some(272)), popup_width(Some(80)), popup_width(None)), ("100".into(), "80".into(), "75%".into()));
        let c = menu_command(&t, "/dev/ttys999", std::path::Path::new("/x/agent-ui"), Some("parked"), "100");
        assert_eq!(
            args(&c),
            ["-u", "-L", "priv", "display-popup", "-c", "/dev/ttys999", "-E", "-w", "100", "-h", "75%", "-x",
                "#{?#{@popup_x},#{E:@popup_x},#{popup_centre_x}}", "-B",
                "/x/agent-ui", "--socket", "priv", "menu", "--client", "/dev/ttys999", "--tab", "parked"]
        );
    }

    /// PARKED's keys hint opens the keybind help exactly as prefix ? does
    /// ([`crate::keys::popup_command`]: its size, not the menu's;
    /// `agent-ui keys --client <tty>` in it). A click with no client says
    /// so, like every other action.
    #[test]
    fn the_keys_hint_opens_agent_ui_keys() {
        let t = Tmux::with_socket(Some(Socket::Name("priv".into())));
        let exe = std::path::Path::new("/x/agent-ui");
        let c = crate::keys::popup_command(&t, "/dev/ttys999", exe, Some(272));
        assert_eq!(
            args(&c),
            ["-u", "-L", "priv", "display-popup", "-c", "/dev/ttys999", "-E", "-B", "-w",
                &crate::keys::POPUP_W.to_string(), "-h", crate::keys::POPUP_H, "-x",
                "#{?#{@popup_x},#{E:@popup_x},#{popup_centre_x}}",
                "/x/agent-ui", "--socket", "priv", "keys", "--client", "/dev/ttys999"]
        );
        // prefix ?'s size, not the menu's: a narrow client gets its width.
        let narrow = args(&crate::keys::popup_command(&t, "/dev/ttys999", exe, Some(80)));
        assert_eq!(narrow[narrow.iter().position(|a| a == "-w").unwrap() + 1], "80");
        let mut a = app();
        a.click(Target::Keys);
        assert_eq!((a.last_act.clone(), a.children.len()), (Some(Target::Keys), 0));
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some("no tmux client"));
    }

    /// A card's diff badge: `agent-ui --socket S diff <win> --client <tty>`
    /// (no client known: without it); nothing without this binary's path.
    /// A click on it spawns nothing here and says nothing.
    #[test]
    fn the_diff_badge_runs_agent_ui_diff() {
        let t = Tmux::with_socket(Some(Socket::Name("priv".into())));
        let exe = Some(std::path::Path::new("/x/agent-ui"));
        let c = diff_command(&t, Some("/dev/ttys999"), exe, "@7").unwrap();
        assert_eq!(c.get_program(), "/x/agent-ui");
        assert_eq!(args(&c), ["--socket", "priv", "diff", "@7", "--client", "/dev/ttys999"]);
        assert_eq!(args(&diff_command(&Tmux::default(), None, exe, "@7").unwrap()), ["diff", "@7"]);
        assert!(diff_command(&t, None, None, "@7").is_none());
        // No client resolved: said, like every other action.
        let mut a = app();
        a.click(Target::Diff("@7".into()));
        assert_eq!((a.last_act.clone(), a.children.len()), (Some(Target::Diff("@7".into())), 0));
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some("no tmux client"));
    }

    /// An insight for a test card: `diff` (added, removed, files), the
    /// dirty files.
    fn insight_with(diff: (u64, u64, usize), dirty: Vec<PathBuf>) -> crate::insight::Insight {
        crate::insight::Insight {
            kind: crate::insight::Kind::Claude,
            transcript: PathBuf::from("/nonexistent/t.jsonl"),
            doing: None,
            todo: None,
            prompt: None,
            ctx_used: None,
            ctx_window: crate::insight::WINDOW_1M,
            diff: Some(crate::insight::DiffStat { added: diff.0, removed: diff.1, files: diff.2 }),
            diff_known: true,
            touched: dirty.len(),
            dirty_files: dirty,
            ..Default::default()
        }
    }

    /// The diff badge under the pointer: a left press opens the diff only
    /// once the card has settled (the chips' guard); a right or middle
    /// press there parks or pins the card, as anywhere else on it.
    #[test]
    fn badge_presses_open_the_diff_or_act_on_the_card() {
        let mut a = app();
        let card = row("main", 1, "@1", &[("state", "running"), ("kind", "claude"), ("summary", "Sidebar"), ("since", "100 running")]);
        let c = crate::collate::Collator::new("en_US.UTF-8");
        let args = crate::view::BuildArgs { client: None, now: 200.0, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) };
        a.view = crate::view::ViewModel::build(&crate::tmux::Snapshot::parse(&card), args);
        let map = [("@1".to_string(), insight_with((48, 12, 3), vec![]))].into_iter().collect();
        crate::insight::fill(&mut a.view, &map);
        let frame = layout(&a.view, 44, 30, &Opts::default());
        a.show(frame, Instant::now());
        let (x, y) = (0..30u16).flat_map(|y| (0..44u16).map(move |x| (x, y)))
            .find(|&(x, y)| matches!(a.shown.target(x, y), Some(Target::Diff(_))))
            .expect("a badge");
        let go = Target::Go { win: "@1".into(), session: "main".into() };
        assert_eq!(a.card_at(x, y), Some(go.clone()));
        assert_eq!(a.card_at(x - 2, y), Some(go));
        let press = format!("\x1b[<0;{};{}M", x + 1, y + 1);
        // Just drawn: ignored, and said.
        a.handle(press.as_bytes());
        assert_eq!(a.last_act, None);
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some("that card just moved · click again"));
        // Settled there: it acts (no client here: says so).
        let frame = a.shown.clone();
        a.arrivals = Default::default();
        a.show(frame, Instant::now() - crate::answer::SETTLE);
        a.handle(press.as_bytes());
        assert_eq!(a.last_act, Some(Target::Diff("@1".into())));
    }

    /// A ROW that just moved under the pointer waits like a chip: a left
    /// press (the jump), a right press (park) or a middle press (pin) on a
    /// row that arrived where it is less than [`crate::answer::SETTLE`] ago
    /// does nothing but say so; the same row once settled acts; a row that
    /// stayed where it was acts at once, as ever.
    #[test]
    fn rows_that_just_moved_wait_to_settle() {
        let mut a = app();
        let view = |ws: &[(&str, u32, &str)]| {
            let rows: Vec<String> = ws.iter().map(|(id, i, title)| {
                row("main", *i, id, &[("state", "idle"), ("kind", "claude"), ("summary", title), ("since", "100 idle")])
            }).collect();
            let c = crate::collate::Collator::new("en_US.UTF-8");
            let args = crate::view::BuildArgs { client: None, now: 200.0, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) };
            crate::view::ViewModel::build(&crate::tmux::Snapshot::parse(&rows.join("\n")), args)
        };
        // Bravo moves down: a new card takes its rows; Alpha stays put.
        let before = layout(&view(&[("@1", 1, "Alpha"), ("@2", 3, "Bravo")]), 44, 30, &Opts::default());
        let after = layout(&view(&[("@1", 1, "Alpha"), ("@3", 2, "Charlie"), ("@2", 3, "Bravo")]), 44, 30, &Opts::default());
        let at = |f: &Frame, name: &str| f.rows.iter().position(|r| r.text().contains(name)).expect(name) as u16;
        let (alpha, bravo_was) = (at(&before, "Alpha"), at(&before, "Bravo"));
        assert_eq!(at(&after, "Alpha"), alpha, "Alpha in place");
        assert_eq!(at(&after, "Charlie"), bravo_was, "Charlie where Bravo was");
        let go = |w: &str| Target::Go { win: w.into(), session: "main".into() };
        assert_eq!(after.target(5, bravo_was), Some(&go("@3")));
        let press = |b: u8, y: u16| format!("\x1b[<{b};6;{}M\x1b[<{b};6;{}m", y + 1, y + 1);
        let moved = Some("that card just moved · click again");
        let msg = |a: &App| a.msg.as_ref().map(|m| m.0.clone());
        // On screen for a while, then the relayout lands just now.
        a.show(before, Instant::now() - Duration::from_secs(5));
        a.show(after.clone(), Instant::now());
        // Left, right and middle on the row that just moved: refused, said.
        for b in [0u8, 2, 1] {
            a.msg = None;
            a.handle(press(b, bravo_was).as_bytes());
            assert_eq!((a.last_act.clone(), a.last_park.clone()), (None, None), "button {b}");
            assert_eq!(msg(&a).as_deref(), moved, "button {b}");
        }
        // The unmoved row: at once.
        a.msg = None;
        a.handle(press(0, alpha).as_bytes());
        assert_eq!(a.last_act, Some(go("@1")));
        assert_ne!(msg(&a).as_deref(), moved);
        a.handle(press(2, alpha).as_bytes());
        assert_eq!(a.last_park, Some(("@1".into(), "main".into())));
        // The moved row once it has sat there SETTLE: it acts (spinner
        // redraws of the same frame never restart its clock).
        a.last_act = None;
        a.moved = Default::default();
        a.show(after.clone(), Instant::now() - crate::answer::SETTLE);
        a.show(after, Instant::now());
        a.handle(press(0, bravo_was).as_bytes());
        assert_eq!(a.last_act, Some(go("@3")));
        a.handle(press(2, bravo_was).as_bytes());
        assert_eq!(a.last_park, Some(("@3".into(), "main".into())));
    }

    /// The first frame a sidebar shows has nothing under the pointer before
    /// it: its rows are trusted at once.
    #[test]
    fn the_first_frame_rows_act_at_once() {
        let mut a = app();
        let card = row("main", 1, "@1", &[("state", "idle"), ("kind", "claude"), ("summary", "Alpha"), ("since", "100 idle")]);
        let c = crate::collate::Collator::new("en_US.UTF-8");
        let args = crate::view::BuildArgs { client: None, now: 200.0, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) };
        let f = layout(&crate::view::ViewModel::build(&crate::tmux::Snapshot::parse(&card), args), 44, 30, &Opts::default());
        let y = f.rows.iter().position(|r| r.text().contains("Alpha")).unwrap() + 1;
        a.show(f, Instant::now());
        a.handle(format!("\x1b[<0;6;{y}M\x1b[<0;6;{y}m").as_bytes());
        assert_eq!(a.last_act, Some(Target::Go { win: "@1".into(), session: "main".into() }));
    }

    /// A SPACE HEADER and a SHELL ROW that just moved under the pointer
    /// wait like an agent row: a left press on either does nothing but say
    /// so; settled, it goes there. A right or middle press on them was
    /// never a park or a pin, moved or not.
    #[test]
    fn headers_and_shells_that_just_moved_wait_to_settle() {
        let mut a = app();
        let view = |extra: bool| {
            let mut rows = vec![
                row("main", 0, "@900", &[("home", "1"), ("space_index", "1")]),
                row("main", 1, "@1", &[("state", "idle"), ("kind", "claude"), ("summary", "Alpha"), ("since", "100 idle"), ("space_index", "1")]),
                row("main", 5, "@4", &[("summary", "Termy"), ("space_index", "1")]),
                row("work", 0, "@901", &[("home", "1"), ("space_index", "2")]),
                row("work", 1, "@2", &[("state", "idle"), ("kind", "claude"), ("summary", "Bravo"), ("since", "100 idle"), ("space_index", "2")]),
            ];
            if extra {
                rows.insert(2, row("main", 2, "@3", &[("state", "running"), ("kind", "claude"), ("summary", "Charlie"), ("since", "100 running"), ("space_index", "1")]));
            }
            rows.push("\x1fclient\x1f/dev/ttys999\x1f@1\x1fmain\x1fon\x1fall".into());
            let s = crate::tmux::Snapshot::parse(&rows.join("\n"));
            let c = crate::collate::Collator::new("en_US.UTF-8");
            let args = crate::view::BuildArgs { client: Some("/dev/ttys999"), now: 200.0, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) };
            let mut v = crate::view::ViewModel::build(&s, args);
            v.apply_scope(&s);
            v
        };
        let (before, after) = (layout(&view(false), 44, 40, &Opts::default()), layout(&view(true), 44, 40, &Opts::default()));
        // Where a target's span starts: (x, y).
        let find = |f: &Frame, t: &Target| {
            f.rows.iter().enumerate().find_map(|(y, r)| r.targets.iter().find(|s| &s.2 == t).map(|s| (s.0, y as u16))).unwrap_or_else(|| panic!("{t:?}"))
        };
        let (head, shell) = (Target::Session("work".into()), Target::Shell { win: "@4".into(), session: "main".into() });
        let (h0, h1, s0, s1) = (find(&before, &head), find(&after, &head), find(&before, &shell), find(&after, &shell));
        assert!(h1.1 > h0.1 && s1.1 > s0.1, "both moved down: {h0:?}→{h1:?}, {s0:?}→{s1:?}");
        assert_eq!((after.target(h1.0, h1.1), after.target(s1.0, s1.1)), (Some(&head), Some(&shell)));
        let press = |b: u8, (x, y): (u16, u16)| format!("\x1b[<{b};{};{}M\x1b[<{b};{};{}m", x + 1, y + 1, x + 1, y + 1);
        let moved = Some("that card just moved · click again");
        let msg = |a: &App| a.msg.as_ref().map(|m| m.0.clone());
        a.show(before, Instant::now() - Duration::from_secs(5));
        a.show(after.clone(), Instant::now());
        for at in [h1, s1] {
            a.msg = None;
            a.handle(press(0, at).as_bytes());
            assert_eq!(a.last_act, None, "{at:?}");
            assert_eq!(msg(&a).as_deref(), moved, "{at:?}");
            // Right and middle: never a park or a pin on these, nor a
            // "just moved" for a press that would have done nothing anyway.
            for b in [2u8, 1] {
                a.msg = None;
                a.handle(press(b, at).as_bytes());
                assert_eq!((a.last_act.clone(), a.last_park.clone()), (None, None), "{at:?} button {b}");
                assert_ne!(msg(&a).as_deref(), moved, "{at:?} button {b}");
            }
        }
        // Settled: they act (here: no client, so nothing really moves).
        a.moved = Default::default();
        a.show(after.clone(), Instant::now() - crate::answer::SETTLE);
        a.show(after, Instant::now());
        a.handle(press(0, h1).as_bytes());
        assert_eq!(a.last_act, Some(head));
        a.handle(press(0, s1).as_bytes());
        assert_eq!(a.last_act, Some(shell));
    }

    /// One row, `targets` as given, 34 wide.
    fn one_row(targets: Vec<(u16, u16, Target)>) -> Frame {
        let r = crate::sidebar::layout::Row { targets, ..Default::default() };
        Frame { width: 34, height: 1, rows: vec![r], ..Frame::default() }
    }

    /// A plain press of button `b` at 0-based (x, y).
    fn press_at(b: u8, x: u16, y: u16) -> String {
        format!("\x1b[<{b};{};{}M\x1b[<{b};{};{}m", x + 1, y + 1, x + 1, y + 1)
    }

    const MOVED: &str = "that card just moved · click again";

    /// The guard goes by CELL, not by where a span starts: on a folded
    /// shells line (`❯ zsh  ❯ nvim` → `❯ cargo  ❯ nvim`), shell 1's pill
    /// grows from the same start over cells shell 2 held; a press there is
    /// aimed at shell 2 and must not jump to shell 1. A cell that kept its
    /// shell acts at once.
    #[test]
    fn a_pill_that_grows_from_its_start_still_waits() {
        let mut a = app();
        let sh = |w: &str| Target::Shell { win: w.into(), session: "main".into() };
        let before = one_row(vec![(2, 7, sh("@4")), (9, 15, sh("@5"))]);
        let after = one_row(vec![(2, 10, sh("@4")), (12, 18, sh("@5"))]);
        a.show(before, Instant::now() - Duration::from_secs(5));
        a.show(after, Instant::now());
        assert_eq!(a.shown.target(9, 0), Some(&sh("@4")), "shell 1 now where shell 2 was");
        a.handle(press_at(0, 9, 0).as_bytes());
        assert_eq!(a.last_act, None);
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some(MOVED));
        a.handle(press_at(0, 3, 0).as_bytes());
        assert_eq!(a.last_act, Some(sh("@4")), "a cell shell 1 always held");
    }

    /// A kid strip (the `↳` head, one pill per child, the parent's whole-row
    /// span under them): K1's pill grows (`✻ ⠋` → `✻ ◉ perm`) and K2 slides
    /// right, so a press where K2 was lands on K1; the reverse, K1 shrinks,
    /// and the cells K2 left fall through to the PARENT's span (settled at
    /// x0 0 for ages): both wait, left, right and middle alike. Spinner
    /// redraws of the same strip restart nothing.
    #[test]
    fn a_kid_strip_that_reflows_waits() {
        let go = |w: &str| Target::Go { win: w.into(), session: "main".into() };
        let narrow = || one_row(vec![(3, 6, Target::Kids("@1".into())), (7, 10, go("@2")), (12, 15, go("@3")), (0, 34, go("@1"))]);
        let wide = || one_row(vec![(3, 6, Target::Kids("@1".into())), (7, 16, go("@2")), (18, 21, go("@3")), (0, 34, go("@1"))]);
        // (frames before → after, the press's x, what it resolves to now)
        for (from, to, x, now_at) in [(narrow(), wide(), 13u16, go("@2")), (wide(), narrow(), 19, go("@1"))] {
            let mut a = app();
            a.show(from, Instant::now() - Duration::from_secs(5));
            a.show(to.clone(), Instant::now());
            assert_eq!(nav_at(&a.shown, x, 0), Some(now_at.clone()));
            for b in [0u8, 2, 1] {
                a.msg = None;
                a.handle(press_at(b, x, 0).as_bytes());
                assert_eq!((a.last_act.clone(), a.last_park.clone()), (None, None), "x {x} button {b}");
                assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some(MOVED), "x {x} button {b}");
            }
            // K1's first cell held K1 throughout: at once.
            a.handle(press_at(0, 8, 0).as_bytes());
            assert_eq!(a.last_act, Some(go("@2")), "x {x}");
            // Sat there SETTLE, redrawn meanwhile: it acts.
            let mut a = app();
            a.show(to.clone(), Instant::now() - Duration::from_secs(5));
            a.show(to.clone(), Instant::now() - crate::answer::SETTLE);
            a.show(to, Instant::now());
            a.handle(press_at(0, x, 0).as_bytes());
            assert_eq!(a.last_act, Some(now_at), "x {x} settled");
        }
    }

    /// The compact message drawn OVER the dock's last row ([`Frame::said`])
    /// hides its chips a while; when it expires they are back where they
    /// were, and a press on one acts at once (not "just moved", whose own
    /// message would hide them again). A chip that changed while covered
    /// still waits.
    #[test]
    fn a_message_over_a_row_moves_nothing_under_it() {
        let ses = |s: &str| Target::Session(s.into());
        let dock = || vec![(0, 6, ses("main")), (7, 13, ses("work"))];
        let covered = || {
            let mut f = one_row(vec![]);
            f.said = Some(0);
            f
        };
        let mut a = app();
        a.show(one_row(dock()), Instant::now() - Duration::from_secs(10));
        a.show(covered(), Instant::now() - Duration::from_secs(4));
        a.show(covered(), Instant::now() - Duration::from_secs(1));
        a.show(one_row(dock()), Instant::now());
        a.handle(press_at(0, 8, 0).as_bytes());
        assert_eq!(a.last_act, Some(ses("work")));
        assert_ne!(a.msg.as_ref().map(|m| m.0.as_str()), Some(MOVED));
        // The chips swapped while covered: a press where `work` was waits.
        let mut a = app();
        a.show(one_row(dock()), Instant::now() - Duration::from_secs(10));
        a.show(covered(), Instant::now() - Duration::from_secs(4));
        a.show(one_row(vec![(0, 6, ses("work")), (7, 13, ses("main"))]), Instant::now());
        a.handle(press_at(0, 8, 0).as_bytes());
        assert_eq!(a.last_act, None);
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some(MOVED));
    }

    /// COMPACT, no blank row above the dock: "click again" is drawn over
    /// PARKED's row, its ` P1` chip moved to the row's start, over the space
    /// caps PARKED shared the row with. The cap the refused press was aimed
    /// at is under the chip now: a second press there, as told, never opens
    /// the stash (the chip there is no click). Once the message is gone,
    /// the cap is back where it was before the message, settled: it acts.
    #[test]
    fn click_again_never_opens_the_stash() {
        use crate::sidebar::mode::Mode;
        let view = |n: usize| {
            let mut rows = Vec::new();
            for k in 0..n {
                let (s, i) = (format!("s{k}"), (k + 1).to_string());
                rows.push(row(&s, 0, &format!("@{}", 900 + k), &[("home", "1"), ("space_index", &i)]));
                rows.push(row(&s, 1, &format!("@{}", k + 1), &[("state", "idle"), ("kind", "claude"), ("summary", &format!("Agent {k}")),
                    ("since", "100 idle"), ("space_index", &i)]));
            }
            rows.push(row("stash", 1, "@991", &[("summary", "x"), ("stash_label", "Parked"), ("stash_ts", "5")]));
            rows.push("\x1fclient\x1f/dev/ttys999\x1f@1\x1fs0\x1fon\x1fall".into());
            let s = crate::tmux::Snapshot::parse(&rows.join("\n"));
            let c = crate::collate::Collator::new("en_US.UTF-8");
            let args = crate::view::BuildArgs { client: Some("/dev/ttys999"), now: 200.0, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) };
            let mut v = crate::view::ViewModel::build(&s, args);
            v.apply_scope(&s);
            v
        };
        let opts = |msg: Option<&str>| Opts { mode: Mode::Compact, now: Some(200.0), msg: msg.map(String::from), ..Opts::default() };
        // A dock whose PARKED row starts with a space cap, no blank row free.
        let mut found = None;
        'look: for n in 2..10 {
            let v = view(n);
            for h in (6..40u16).rev() {
                let (plain, said) = (layout(&v, 14, h, &opts(None)), layout(&v, 14, h, &opts(Some(MOVED))));
                if plain.parked.is_empty() || said.said != Some(plain.parked.start) {
                    continue;
                }
                let y = plain.parked.start as u16;
                if let Some(x) = (0..3u16).find(|&x| matches!(plain.target(x, y), Some(Target::Session(_)))) {
                    found = Some((plain, said, x, y));
                    break 'look;
                }
            }
        }
        let (plain, said, x, y) = found.expect("PARKED sharing its row with a cap, no blank row above the dock");
        let cap = plain.target(x, y).cloned().unwrap();
        assert!(said.rows[usize::from(y)].text().contains("P1"), "{:?}", said.rows[usize::from(y)].text());
        assert_eq!(said.target(x, y), None, "the chip drawn over the cap is no stash");
        let blank = Frame { width: 14, height: plain.height, rows: vec![Row::default(); plain.rows.len()], ..Frame::default() };
        let ago = |s: f64| Instant::now() - Duration::from_secs_f64(s);
        // The caps just reflowed under the pointer: refused, said.
        let mut a = app();
        a.show(blank.clone(), ago(5.0));
        a.show(plain.clone(), Instant::now());
        a.handle(press_at(0, x, y).as_bytes());
        assert_eq!(a.last_act, None);
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some(MOVED));
        // The message over PARKED's row: clicking again there does nothing.
        a.show(said.clone(), Instant::now());
        a.msg = None;
        a.handle(press_at(0, x, y).as_bytes());
        assert_eq!(a.last_act, None, "never the stash");
        // The message gone, the cap where it was before it: at once.
        let mut a = app();
        a.show(blank, ago(10.0));
        a.show(plain.clone(), ago(6.0));
        a.show(said, ago(5.9));
        a.show(plain, Instant::now());
        a.handle(press_at(0, x, y).as_bytes());
        assert_eq!(a.last_act, Some(cap));
    }

    /// PARKED's chip itself waits like a row when it just moved under the
    /// pointer (the dock reflowed), and acts once settled.
    #[test]
    fn a_stash_chip_that_just_moved_waits() {
        let mut a = app();
        a.show(one_row(vec![(0, 3, Target::Session("main".into())), (4, 7, Target::Stash)]), Instant::now() - Duration::from_secs(5));
        a.show(one_row(vec![(0, 3, Target::Stash), (4, 7, Target::Session("main".into()))]), Instant::now());
        a.handle(press_at(0, 1, 0).as_bytes());
        assert_eq!(a.last_act, None);
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some(MOVED));
        let mut a = app();
        a.show(one_row(vec![(0, 3, Target::Stash)]), Instant::now() - Duration::from_secs(5));
        a.show(one_row(vec![(0, 3, Target::Stash)]), Instant::now());
        a.handle(press_at(0, 1, 0).as_bytes());
        assert_eq!(a.last_act, Some(Target::Stash));
    }

    /// A refused press and a later one in the same read: the later one
    /// acts, and the refusal still says so.
    #[test]
    fn a_refusal_keeps_its_word_in_a_busy_read() {
        let mut a = app();
        let go = |w: &str| Target::Go { win: w.into(), session: "main".into() };
        let mut before = one_row(vec![(0, 34, go("@1"))]);
        // (A family chip: its click says nothing of its own.)
        before.rows.push(crate::sidebar::layout::Row { targets: vec![(0, 34, Target::Kids("@2".into()))], ..Default::default() });
        let mut after = before.clone();
        after.rows[0].targets = vec![(0, 34, go("@3"))];
        a.show(before, Instant::now() - Duration::from_secs(5));
        a.show(after, Instant::now());
        // A right press on the row that just moved, then a left on the chip.
        a.handle(format!("{}{}", press_at(2, 3, 0), press_at(0, 3, 1)).as_bytes());
        assert_eq!((a.last_park.clone(), a.last_act.clone()), (None, Some(Target::Kids("@2".into()))));
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some(MOVED));
    }

    /// The shared files `agent-ui diff` reads: `<server>-<win>.files` in
    /// `insight-files`' format, mode 0600, written when they change, gone
    /// when the window has no dirty file left; the first sync sweeps this
    /// server's stale ones (never another server's).
    #[test]
    fn dirty_files_are_published_for_the_diff_popup() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("agentui-published-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (repo, dir) = (base.join("repo"), base.join("state"));
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("77-9.files"), "stale").unwrap();
        std::fs::write(dir.join("88-9.files"), "another server").unwrap();
        let mut p = crate::insight::Published::new(dir.clone(), "77".into());
        let files = vec![repo.join("src/a.rs"), repo.join("b.md"), PathBuf::from("/nowhere/c.rs")];
        let map = [("@3".to_string(), insight_with((5, 1, 2), files)), ("@4".to_string(), insight_with((0, 0, 0), vec![]))]
            .into_iter()
            .collect();
        // Not before a complete pass: nothing swept.
        crate::insight::Published::new(dir.clone(), "77".into()).sync(&map, false);
        assert!(dir.join("77-9.files").exists());
        p.sync(&map, true);
        let path = crate::insight::files_path_in(&dir, "77", "@3");
        assert_eq!(path, dir.join("77-3.files"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{}\n\tsrc/a.rs\n\tb.md\n", repo.display()));
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!dir.join("77-9.files").exists() && !dir.join("77-4.files").exists() && dir.join("88-9.files").exists());
        // Unchanged: not written again; gone: removed.
        std::fs::write(&path, "kept").unwrap();
        p.sync(&map, true);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept");
        p.sync(&std::collections::BTreeMap::new(), true);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The insight worker's results reach the view as they land, with no
    /// snapshot ([`App::take_insights`]); the loop looks for them only while
    /// the worker holds one ([`App::insights_due`]).
    #[test]
    fn insights_land_without_a_snapshot() {
        let mut a = app();
        assert_eq!(a.insights_due(Instant::now()), None);
        let insights = crate::insight::Insights::with(|| {
            let none = PathBuf::from("/nonexistent");
            crate::insight::Engine::new(none.clone(), none.clone(), none, Box::new(crate::pins::LiveProcs))
        });
        a.board = crate::insight::Board::new(insights, PathBuf::from("/nonexistent/insight"));
        // (No client row, so no server to elect over: solo, its own engine;
        // a window, so not a failed snapshot.)
        a.core.snapshot = crate::tmux::Snapshot::parse(&row("main", 1, "@1", &[]));
        a.board.refresh(&a.core.snapshot, None);
        assert!(a.board.runs() && !a.board.holder());
        a.insight_gen = a.board.generation();
        let t0 = Instant::now();
        while a.board.pending() && t0.elapsed() < Duration::from_secs(5) {
            assert!(a.insights_due(Instant::now()).is_some());
            std::thread::sleep(Duration::from_millis(5));
        }
        let before = a.insight_gen;
        a.take_insights();
        assert!(a.insight_gen > before);
        assert_eq!(a.insights_due(Instant::now()), None);
    }

    /// An App over a tmux socket that does not exist (no command here can
    /// start a server) and no client (so no action runs: click() says "no
    /// tmux client"), showing an empty 34x30 frame.
    impl App {
        /// [`App::handle_with`], nothing drawn.
        fn handle(&mut self, data: &[u8]) {
            self.handle_with(data, &mut |_| {});
        }
    }

    fn app() -> App {
        let tmux = Tmux::with_socket(Some(Socket::Name(format!("agentui-u3-none-{}", std::process::id()))));
        let link = WeztermLink::new("/nonexistent/wezterm".into(), None, None, None);
        let mut a = App::new(tmux, link, Notices::default());
        a.shown = layout(&a.view, 34, 30, &Opts::default());
        a
    }

    /// A failed snapshot (here: no server) keeps the last good snapshot,
    /// view and client, and the next refresh comes a [`TICK`] later.
    #[test]
    fn a_failed_snapshot_keeps_the_last_frame() {
        let mut a = app();
        a.notices = Notices::register(&[format!("com.mackhaymond.agent-ui.test.{}.stale", std::process::id())]);
        a.link.client = Some("/dev/ttys999".into());
        a.core.snapshot = Snapshot::parse(&[
            row("main", 1, "@1", &[("state", "idle"), ("summary", "Kept one")]),
            "\x1fclient\x1f/dev/ttys999\x1f@1\x1fmain".into(),
        ].join("\n"));
        a.view = build_view(&mut a.core, Some("/dev/ttys999"), None).0;
        let shows = |a: &App| layout(&a.view, 34, 30, &Opts::default()).rows.iter().any(|r| r.text().contains("Kept one"));
        assert!(shows(&a) && !a.stale);
        a.refresh();
        assert!(a.stale && shows(&a) && !a.gone);
        assert_eq!((a.core.snapshot.windows.len(), a.link.client.as_deref()), (1, Some("/dev/ttys999")));
        assert_eq!(a.cadence(), TICK);
    }

    /// Failed snapshots (here: no tmux server at all) still look at the
    /// WezTerm tab: a sidebar left alone in it exits; one beside another
    /// pane stays.
    #[test]
    fn alone_in_its_tab_over_failed_snapshots_exits() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("agentui-alone-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("wezterm");
        std::fs::write(&exe, "#!/bin/sh\nexec cat \"$(dirname \"$0\")/panes.json\"\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        for (panes, gone) in [(r#"[{"tab_id":1,"pane_id":10},{"tab_id":1,"pane_id":11}]"#, false), (r#"[{"tab_id":1,"pane_id":10}]"#, true)] {
            std::fs::write(d.join("panes.json"), panes).unwrap();
            let mut a = app();
            a.link = WeztermLink::new(exe.to_string_lossy().into(), None, None, Some("10".into()));
            a.refresh();
            assert_eq!((a.stale, a.gone), (true, gone), "{panes}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn clicks_act_once_and_hand_focus_back() {
        let mut a = app();
        // A click on the parked row (the dock's, over its bottom cap) acts on
        // the release-less press.
        let y = a.shown.parked.start + 1;
        a.handle(format!("\x1b[<0;3;{y}M\x1b[<0;3;{y}m").as_bytes());
        assert_eq!((a.focus_backs, a.last_act.clone()), (1, Some(Target::Stash)));
        // Motion and releases alone do nothing.
        a.last_act = None;
        a.handle(b"\x1b[<32;3;20M\x1b[<0;3;20m");
        assert_eq!((a.focus_backs, a.last_act.clone()), (1, None));
    }

    /// A perm card's chip trusts a left press only once that same chip has
    /// sat under the pointer [`crate::answer::SETTLE`], however often the
    /// frame redraws meanwhile (a working agent's spinner every 125 ms), and
    /// starts over when another prompt's chip takes the cell. A right or
    /// middle press on a chip acts on the card (park / pin).
    #[test]
    fn answer_chips_wait_for_their_frame_to_settle() {
        let mut a = app();
        let view = |since: &str| {
            let rows = [
                row("main", 1, "@1", &[("state", "needs-input"), ("kind", "claude"), ("detail_kind", "perm"),
                    ("detail", "Bash ls"), ("summary", "Perm"), ("since", &format!("{since} needs-input"))]),
                row("main", 2, "@2", &[("state", "running"), ("kind", "claude"), ("summary", "Busy"), ("since", "100 running")]),
            ];
            let c = crate::collate::Collator::new("en_US.UTF-8");
            let args = crate::view::BuildArgs { client: None, now: 200.0, collator: &c, git: None, log: vec![], watcher_age: Some(1.0) };
            crate::view::ViewModel::build(&crate::tmux::Snapshot::parse(&rows.join("\n")), args)
        };
        let frame = |v: &crate::view::ViewModel, spin: usize| layout(v, 34, 30, &Opts { spin, ..Opts::default() });
        let (v100, v150) = (view("100"), view("150"));
        let ms = |n: u64| Instant::now() - Duration::from_millis(n);
        // The spinner really redraws the frame.
        assert_ne!(frame(&v100, 0).rows.iter().map(|r| r.text()).collect::<Vec<_>>(),
            frame(&v100, 1).rows.iter().map(|r| r.text()).collect::<Vec<_>>());
        a.show(frame(&v100, 0), ms(300));
        let (x, y) = (0..30u16).flat_map(|y| (0..34u16).map(move |x| (x, y)))
            .find(|&(x, y)| matches!(a.shown.target(x, y), Some(Target::Answer { allow: true, .. })))
            .expect("a chip");
        let press = format!("\x1b[<0;{};{}M", x + 1, y + 1);
        // On screen 300 ms, redrawn every 125 ms since: not settled.
        a.show(frame(&v100, 1), ms(175));
        a.show(frame(&v100, 2), ms(50));
        a.handle(press.as_bytes());
        assert_eq!(a.last_act, None);
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some("that card just moved · click again"));
        // The same chip there 450 ms, spinner or not: it answers (here:
        // refused, no server).
        a.arrivals = Default::default();
        a.show(frame(&v100, 0), ms(450));
        a.show(frame(&v100, 3), ms(100));
        a.handle(press.as_bytes());
        assert!(matches!(&a.last_act, Some(Target::Answer { win, allow: true, prompt, .. }) if win == "@1" && prompt == "100 Bash ls"));
        // Another prompt's chip in the same cell: its own clock.
        a.last_act = None;
        a.show(frame(&v150, 4), ms(50));
        a.handle(press.as_bytes());
        assert_eq!(a.last_act, None);
        // Right / middle press on a chip: the card's own target.
        assert_eq!(a.card_at(x, y), Some(Target::Go { win: "@1".into(), session: "main".into() }));
        a.handle(format!("\x1b[<2;{};{}M", x + 1, y + 1).as_bytes());
        assert_eq!(a.last_park, Some(("@1".into(), "main".into())));
    }

    /// A family chip or a strip's `↳` ([`Target::Kids`]): a left press
    /// opens or folds the family here; a right or middle press acts on the
    /// PARENT, never on the strip's first child.
    #[test]
    fn kids_head_presses_act_on_the_parent() {
        let mut a = app();
        let go = |w: &str| Target::Go { win: w.into(), session: "main".into() };
        // A strip row: the `↳` head, two pills, the row's own (the parent).
        let strip = crate::sidebar::layout::Row {
            targets: vec![(3, 6, Target::Kids("@1".into())), (7, 10, go("@2")), (12, 15, go("@3")), (0, 34, go("@1"))],
            ..Default::default()
        };
        a.show(Frame { width: 34, height: 1, rows: vec![strip], ..Frame::default() }, Instant::now() - Duration::from_secs(2));
        assert_eq!(a.card_at(4, 0), Some(go("@1")), "the head: the parent");
        assert_eq!(a.card_at(8, 0), Some(go("@2")), "a pill: its child");
        assert_eq!(a.card_at(20, 0), Some(go("@1")));
        // A left press on the head opens the family; a second folds it.
        a.handle(b"\x1b[<0;5;1M");
        assert_eq!(a.kids_open, ["@1"]);
        a.handle(b"\x1b[<0;5;1M");
        assert!(a.kids_open.is_empty());
    }

    /// An asking KEPT card's question ([`Target::Kept`]) is that window's
    /// card: a right press parks it, a middle press pins it (resolved to a
    /// Go on it, in its listed session), and a row that just moved under the
    /// pointer is refused like any card.
    #[test]
    fn an_asking_kept_card_parks_and_pins_like_any() {
        let mut a = app();
        a.core.snapshot = crate::tmux::Snapshot::parse(&crate::tmux::tests::row("work", 3, "@7", &[("state", "idle"), ("kept", "5")]));
        let kept = crate::sidebar::layout::Row { targets: vec![(0, 34, Target::Kept("@7".into()))], ..Default::default() };
        let other = crate::sidebar::layout::Row { targets: vec![(0, 34, Target::Go { win: "@1".into(), session: "main".into() })], ..Default::default() };
        assert!(navigates(&Target::Kept("@7".into())));
        // Just moved under the pointer: refused.
        a.show(Frame { width: 34, height: 1, rows: vec![other], ..Frame::default() }, Instant::now() - Duration::from_secs(2));
        a.show(Frame { width: 34, height: 1, rows: vec![kept.clone()], ..Frame::default() }, Instant::now() - Duration::from_millis(30));
        a.handle(b"\x1b[<2;5;1M");
        assert_eq!((a.last_park.clone(), a.msg.as_ref().map(|m| m.0.clone())), (None, Some("that card just moved · click again".into())));
        // Settled (a fresh sidebar, the row on screen 2 s): the window's card.
        let snap = a.core.snapshot.clone();
        let mut a = app();
        a.core.snapshot = snap;
        a.show(Frame { width: 34, height: 1, rows: vec![kept], ..Frame::default() }, Instant::now() - Duration::from_secs(2));
        assert_eq!(a.card_at(5, 0), Some(Target::Go { win: "@7".into(), session: "work".into() }));
        a.handle(b"\x1b[<2;5;1M");
        assert_eq!(a.last_park, Some(("@7".into(), "work".into())));
        // A gone window is no card.
        assert_eq!(card_of(&crate::tmux::Snapshot::default(), Target::Kept("@9".into())), None);
    }

    /// `PARKED N` runs exactly prefix h's line (tmux.conf.tmpl, read when
    /// the source tree is there), the client in place of `#{client_name}`.
    #[test]
    fn stash_click_is_prefix_h() {
        let t = Tmux::with_socket(Some(Socket::Name("priv".into())));
        let c = stash_command(&t, "/dev/ttys999", std::path::Path::new("/s"));
        assert_eq!(args(&c), ["-u", "-L", "priv", "run-shell", "'/s/stash.sh' unstash '' '/dev/ttys999'"]);
        let conf = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmux.conf.tmpl");
        if let Ok(conf) = std::fs::read_to_string(conf) {
            let bind = conf.lines().find(|l| l.starts_with("bind-key h ")).expect("prefix h");
            assert_eq!(bind, "bind-key h run-shell \"#{HOME}/.config/tmux/scripts/stash.sh unstash '' '#{client_name}'\"");
        }
    }

    /// The shelf's CLOSED line runs prefix X's line, the client for its tty
    /// and the session left to closed-tabs.sh (its fallback_session).
    #[test]
    fn restore_click_is_prefix_x() {
        let t = Tmux::with_socket(Some(Socket::Name("priv".into())));
        let c = restore_command(&t, "/dev/ttys999", std::path::Path::new("/s"));
        assert_eq!(args(&c), ["-u", "-L", "priv", "run-shell", "'/s/closed-tabs.sh' pick-popup '' '/dev/ttys999'"]);
        let conf = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmux.conf.tmpl");
        if let Ok(conf) = std::fs::read_to_string(conf) {
            let bind = conf.lines().find(|l| l.starts_with("bind X ")).expect("prefix X");
            assert!(bind.contains("/closed-tabs.sh pick-popup '#{session_id}' '#{client_tty}'"), "{bind}");
        }
    }

    /// The master's row runs `master.sh show <client>`, both quoted, quietly.
    #[test]
    fn master_click_is_master_sh_show() {
        let t = Tmux::with_socket(Some(Socket::Name("priv".into())));
        let c = master_command(&t, "/dev/ttys999", std::path::Path::new("/s"));
        assert_eq!(args(&c), ["-u", "-L", "priv", "run-shell", &status::quiet("'/s/master.sh' show '/dev/ttys999'")]);
        let odd = master_command(&t, "a'b; c", std::path::Path::new("/s p"));
        assert_eq!(args(&odd)[4], status::quiet(&format!("{} show {}", sh_quote("/s p/master.sh"), sh_quote("a'b; c"))));
    }

    /// A left press on the master's row goes to it, saying so while there is
    /// none to go to (that starts it); right and middle do nothing; one that
    /// just moved under the pointer is refused as any row that navigates.
    #[test]
    fn the_master_row_acts_on_a_left_press_only() {
        let press = |b: u8, y: usize| format!("\x1b[<{b};5;{}M\x1b[<{b};5;{}m", y + 1, y + 1);
        for there in [false, true] {
            let mut a = app();
            let mut rows = vec![row("main", 1, "@1", &[("state", "idle"), ("summary", "Quiet one")]), "\x1fclient\x1f/dev/ttys999\x1f@1\x1fmain".into()];
            if there {
                rows.insert(1, row("master", 1, "@9", &[("state", "idle"), ("master", "1"), ("space_hidden", "1")]));
            }
            a.core.snapshot = Snapshot::parse(&rows.join("\n"));
            a.view = build_view(&mut a.core, Some("/dev/ttys999"), None).0;
            let f = layout(&a.view, 34, 30, &Opts::default());
            let y = f.master.start;
            a.show(f, Instant::now() - Duration::from_secs(5));
            a.link.client = Some("/dev/ttys999".into());
            for b in [1, 2] {
                a.handle(press(b, y).as_bytes());
                assert_eq!((a.last_act.clone(), a.last_park.clone(), a.children.len()), (None, None, 0), "button {b}");
            }
            // (The press alone: its release hands the focus back to tmux,
            // which fails here, with a message of its own.)
            a.handle(format!("\x1b[<0;5;{}M", y + 1).as_bytes());
            assert_eq!((a.last_act.clone(), a.children.len()), (Some(Target::Master), 1));
            assert_eq!(a.msg.as_ref().is_some_and(|m| m.0 == "starting master…"), !there);
        }
        assert!(navigates(&Target::Master) && presses(&Target::Master) && !guarded(&Target::Master));
    }

    /// A plain right press on an agent row parks that window: `stash.sh
    /// stash <win>` through run-shell -b (the line unit-tested here; the
    /// server is missing, so nothing runs), `parking <label>…` in the
    /// footer, then `parked <label>` once a snapshot shows it in the stash.
    /// Anywhere else, or with a modifier, a right press only hands focus back.
    #[test]
    fn right_click_parks_an_agent_row() {
        let mut a = app();
        a.core.snapshot = Snapshot::parse(&[
            row("main", 1, "@1", &[("state", "idle"), ("summary", "Quiet one")]),
            row("main", 2, "@2", &[]),
            "\x1fclient\x1f/dev/ttys999\x1f@2\x1fmain".into(),
        ].join("\n"));
        a.view = build_view(&mut a.core, Some("/dev/ttys999"), None).0;
        a.shown = layout(&a.view, 34, 30, &Opts::default());
        let y = a.shown.agents.start + a.shown.rows[a.shown.agents.clone()].iter().position(|r| r.text().contains("Quiet one")).unwrap();
        let (x, y1) = (5, y + 1);
        a.handle(format!("\x1b[<2;{x};{y1}M\x1b[<2;{x};{y1}m").as_bytes());
        assert_eq!(a.focus_backs, 1);
        assert_eq!((a.last_act.clone(), a.last_park.clone()), (None, Some(("@1".into(), "main".into()))));
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("parking Quiet one…"));
        let stash = a.actions.scripts.join("stash.sh");
        assert_eq!(a.actions.park_line("@1"), format!("{} 'stash' '@1'", sh_quote(&stash.to_string_lossy())));
        // The window shows up in the stash: said so, and no longer tracked.
        a.core.snapshot = Snapshot::parse(&row("stash", 1, "@1", &[("stash_origin", "main")]));
        a.check_park();
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("parked Quiet one"));
        assert!(a.parking.is_none());
        // Right on the parked line, ctrl-right on the row: focus only.
        a.last_park = None;
        a.handle(b"\x1b[<2;3;30M\x1b[<2;3;30m");
        a.handle(format!("\x1b[<18;{x};{y1}M").as_bytes());
        assert_eq!((a.focus_backs, a.last_park.clone(), a.last_act.clone()), (3, None, None));
    }

    /// One idle tab (@1, `more` set) and the client's @2, on screen; the cell
    /// of @1's row.
    fn one_tab(a: &mut App, more: &[(&str, &str)]) -> (u16, u16) {
        set_tab(a, more);
        a.shown = layout(&a.view, 34, 30, &Opts::default());
        let y = a.shown.rows.iter().position(|r| r.text().contains("Quiet one")).unwrap();
        (8, y as u16)
    }

    /// A snapshot lands: @1 with `more` set.
    fn set_tab(a: &mut App, more: &[(&str, &str)]) {
        let set = [&[("state", "idle"), ("summary", "Quiet one")], more].concat();
        a.core.snapshot = Snapshot::parse(&[row("main", 1, "@1", &set), row("main", 2, "@2", &[]),
            "\x1fclient\x1f/dev/ttys999\x1f@2\x1fmain".into()].join("\n"));
        a.view = build_view(&mut a.core, Some("/dev/ttys999"), None).0;
        a.apply_local();
        a.check_park();
    }

    /// What @1's row says it is doing.
    fn doing(a: &App) -> Option<crate::view::Verb> {
        a.view.agents().find(|x| x.window_id == "@1").and_then(|x| x.busy_at(text::now()))
    }

    /// A right press: `parking…` is on screen BEFORE anything is run; a
    /// second press while it shows runs nothing more.
    #[test]
    fn a_park_shows_before_it_runs() {
        use crate::view::Verb;
        let mut a = app();
        let (x, y) = one_tab(&mut a, &[]);
        let mut seen = Vec::new();
        a.handle_with(press_at(2, x, y).as_bytes(), &mut |a| {
            let row = layout(&a.view, 34, 30, &Opts::default()).rows.iter().any(|r| r.text().contains("parking…"));
            seen.push((doing(a), row, a.focus_backs, a.last_park.is_some(), a.pressed.is_some()));
        });
        assert_eq!(seen, [(Some(Verb::Parking), true, 0, false, false)]);
        assert!(a.parking.is_some() && doing(&a) == Some(Verb::Parking));
        let asked = a.parking.as_ref().map(|p| p.asked);
        a.handle(press_at(2, x, y).as_bytes());
        assert_eq!(a.parking.as_ref().map(|p| p.asked), asked, "already on its way");
        assert_eq!(a.msg.as_ref().map(|m| m.0.as_str()), Some("already parking…"));
        // Refused here (it works): said, and the row never claims it.
        let mut a = app();
        let (x, y) = one_tab(&mut a, &[("state", "running")]);
        let mut drawn = 0;
        a.handle_with(press_at(2, x, y).as_bytes(), &mut |_| drawn += 1);
        assert_eq!((drawn, doing(&a), a.parking.is_some()), (0, None, false));
        assert!(a.msg.as_ref().is_some_and(|m| m.0.contains("can't park")), "{:?}", a.msg);
    }

    /// A wake leaves its mark behind: on the awake tab it means nothing, so a
    /// right-click parks it. On one still asleep, or one a script is closing,
    /// nothing is run and it says what is going on.
    #[test]
    fn a_stale_waking_mark_never_blocks_a_park() {
        use crate::view::Verb;
        let waking = format!("waking {}", text::now() as i64 - 5);
        let closing = format!("closing {}", text::now() as i64 - 5);
        let agent = [("kind", "claude"), ("tab_busy", waking.as_str())];
        let mut a = app();
        let (x, y) = one_tab(&mut a, &agent);
        a.handle(press_at(2, x, y).as_bytes());
        assert!(a.parking.is_some() && doing(&a) == Some(Verb::Parking));
        // The old mark is not stash.sh's: nothing has taken over yet.
        set_tab(&mut a, &agent);
        assert!(a.parking.as_ref().is_some_and(|p| !p.marked) && doing(&a) == Some(Verb::Parking));
        for (more, said) in [(vec![("kind", "claude"), ("asleep", "900 claude sid"), ("tab_busy", waking.as_str())], "already waking…"),
            (vec![("kind", "claude"), ("tab_busy", closing.as_str())], "already closing…")] {
            let mut a = app();
            let (x, y) = one_tab(&mut a, &more);
            a.handle(press_at(2, x, y).as_bytes());
            assert_eq!((a.parking.is_some(), a.msg.as_ref().map(|m| m.0.as_str())), (false, Some(said)));
        }
    }

    /// A tab being closed, parked, ... is still gone to by a left click.
    #[test]
    fn a_busy_tab_is_still_gone_to() {
        let mut a = app();
        let mark = format!("closing {}", text::now() as i64);
        let (x, y) = one_tab(&mut a, &[("kind", "claude"), ("tab_busy", &mark)]);
        assert!(a.shown.rows[usize::from(y)].text().contains("closing…"));
        a.handle(press_at(0, x, y).as_bytes());
        assert_eq!(a.last_act, Some(Target::Go { win: "@1".into(), session: "main".into() }));
    }

    /// A closing sidebar waits for the answer still out, not for ever, and
    /// not at all with none.
    #[test]
    fn closing_waits_for_an_answer() {
        let mut a = app();
        let t = Instant::now();
        a.finish_answers(Duration::from_secs(5));
        assert!(t.elapsed() < Duration::from_millis(100), "none out");
        a.answering = 1;
        let tx = a.answers.0.clone();
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let _ = tx.send(("@1".into(), "p".into(), Ok("allowed".into())));
        });
        a.finish_answers(Duration::from_secs(5));
        assert!(a.answering == 0 && (Duration::from_millis(100)..Duration::from_secs(4)).contains(&t.elapsed()));
        late.join().unwrap();
        a.answering = 1;
        let t = Instant::now();
        a.finish_answers(Duration::from_millis(100));
        assert!((Duration::from_millis(100)..Duration::from_secs(2)).contains(&t.elapsed()), "bounded");
    }

    /// stash.sh's own mark takes over, and cleared with the tab still there
    /// is its refusal: the row is itself again at once, the note gone. With
    /// no mark ever seen, this sidebar's word lapses by itself.
    #[test]
    fn a_refused_park_clears() {
        use crate::view::Verb;
        let mut a = app();
        let (x, y) = one_tab(&mut a, &[]);
        a.handle(press_at(2, x, y).as_bytes());
        let mark = format!("parking {}", text::now() as i64);
        set_tab(&mut a, &[("tab_busy", &mark)]);
        assert!(a.local.is_empty() && doing(&a) == Some(Verb::Parking), "the script's mark alone");
        assert!(a.parking.as_ref().is_some_and(|p| p.marked) && a.msg.is_some());
        set_tab(&mut a, &[]);
        assert_eq!((doing(&a), a.parking.is_some(), a.msg.clone()), (None, false, None));
        // No mark: until PARK_ACK, then the row is its state.
        a.handle(press_at(2, x, y).as_bytes());
        set_tab(&mut a, &[]);
        assert_eq!(doing(&a), Some(Verb::Parking));
        a.local[0].until = Instant::now();
        a.apply_local();
        assert_eq!(doing(&a), None);
    }

    /// Any left press draws its target pressed once, before the focus
    /// hand-back and the act, and not after.
    #[test]
    fn a_press_is_drawn_before_it_acts() {
        let mut a = app();
        let (x, y) = one_tab(&mut a, &[]);
        let t = Target::Go { win: "@1".into(), session: "main".into() };
        let mut seen = Vec::new();
        a.handle_with(press_at(0, x, y).as_bytes(), &mut |a| seen.push((a.pressed.clone(), a.focus_backs, a.last_act.clone())));
        assert_eq!(seen, [(Some((t.clone(), y)), 0, None)]);
        assert_eq!((a.pressed.clone(), a.last_act.clone()), (None, Some(t)));
        // Nothing under it, or a family chip (its own next frame): none.
        let mut drawn = 0;
        a.handle_with(press_at(0, 0, 200).as_bytes(), &mut |_| drawn += 1);
        assert_eq!(drawn, 0);
        assert!(presses(&Target::Stash) && !presses(&Target::Kids("@1".into())));
    }

    /// An answer runs on its own thread: the card says `allowing…` at once,
    /// a second click starts no second answer nor jumps to the tab, and a
    /// refusal (here: no server) is said and gives the card back.
    #[test]
    fn an_answer_never_blocks_nor_doubles() {
        use crate::view::Verb;
        let mut a = app();
        let ask = [("state", "needs-input"), ("kind", "claude"), ("detail_kind", "perm"), ("detail", "Bash ls"), ("since", "100 needs-input")];
        one_tab(&mut a, &ask);
        let (x, y) = (0..30u16).flat_map(|y| (0..34u16).map(move |x| (x, y)))
            .find(|&(x, y)| matches!(a.shown.target(x, y), Some(Target::Answer { allow: true, .. }))).expect("a chip");
        a.arrivals = Default::default();
        a.show(a.shown.clone(), Instant::now() - Duration::from_secs(2));
        a.handle(press_at(0, x, y).as_bytes());
        let card = |a: &App| a.view.needs[0].agent.busy_at(text::now());
        assert_eq!((a.answering, card(&a)), (1, Some(Verb::Allowing)));
        a.last_act = None;
        a.handle(press_at(0, x, y).as_bytes());
        let after = layout(&a.view, 34, 30, &Opts::default());
        assert!(matches!(after.target(x, y), Some(Target::Go { .. })), "the chip's cell is the card's now");
        a.shown = after;
        a.handle(press_at(0, x, y).as_bytes());
        assert_eq!((a.answering, a.last_act.clone()), (1, None));
        for _ in 0..200 {
            a.take_answers();
            if a.answering == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!((a.answering, card(&a)), (0, None));
        assert!(a.msg.is_some());
        // One that went out: the card waits for the snapshot without it.
        a.mark_local("@1", Verb::Allowing, ANSWER_MAX, Some("100 Bash ls".into()));
        a.answers.0.send(("@1".into(), "100 Bash ls".into(), Ok("allowed Quiet one".into()))).unwrap();
        a.take_answers();
        a.settle_answers();
        assert_eq!((card(&a), a.msg.as_ref().map(|m| m.0.as_str())), (Some(Verb::Allowing), Some("allowed Quiet one")));
        set_tab(&mut a, &[("state", "idle")]);
        a.settle_answers();
        assert!(a.local.is_empty());
    }

    /// After a click on the pause banner its files are read on the
    /// spinner's ticks until the banner moves ([`PAUSE_POLL`] at most).
    #[test]
    fn a_banner_click_is_watched_closely() {
        let mut a = app();
        let now = Instant::now();
        a.pause_phase = Some(pause::Phase::Ready { labels: vec!["One".into()] });
        assert!(a.pause_due(now).is_none());
        a.pause_acted("resume".into());
        assert_eq!(a.pause_due(now), Some(now + SPIN_EVERY));
        assert!(a.pause_due(now + PAUSE_POLL + Duration::from_secs(1)).is_none(), "not for ever");
        a.pause_acted("resume".into());
        a.pause_phase = None;
        assert!(a.pause_due(now).is_none(), "the banner moved");
    }

    /// While a tab is starting the refresh is a second away: its agent
    /// coming up posts no notice.
    #[test]
    fn a_starting_tab_is_watched() {
        let mut a = app();
        a.notices = Notices::register(&[format!("com.mackhaymond.agent-ui.test.{}.born", std::process::id())]);
        set_tab(&mut a, &[]);
        assert_eq!(a.cadence(), FALLBACK);
        let born = (text::now() as i64 - 2).to_string();
        set_tab(&mut a, &[("kind", "claude"), ("born", &born)]);
        assert_eq!((a.cadence(), doing(&a)), (STARTING_TICK, Some(crate::view::Verb::Starting)));
    }

    #[test]
    fn modified_clicks_hand_focus_back_without_acting() {
        let mut a = app();
        for b in [4u16, 8, 16, 2, 1, 18] {
            a.handle(format!("\x1b[<{b};3;30M\x1b[<{b};3;30m").as_bytes());
        }
        assert_eq!((a.focus_backs, a.last_act.clone()), (6, None));
        // The wheel neither acts nor takes focus; typing is forwarded.
        a.handle(b"\x1b[<64;3;30M\x1b[<65;3;30M");
        assert_eq!(a.focus_backs, 6);
        a.handle(b"x");
        assert_eq!(a.focus_backs, 7);
    }

    #[test]
    fn option_v_is_taken_out_of_typing() {
        assert_eq!(take_scope_keys(b"c\x1bvd\x1b[v\x1bs\x1bV"), (b"cd\x1b[v\x1bs".to_vec(), b"vV".to_vec()));
        assert_eq!(take_scope_keys(b"\x1b\x1bv"), (b"\x1b".to_vec(), b"v".to_vec()));
        assert_eq!(take_scope_keys(b"v\x1b"), (b"v\x1b".to_vec(), Vec::new()));
    }

    /// Option-V flips the VIEW, Option-Shift-V the scope; the set fails
    /// here (no server), so the view stays and the footer says why. Focus
    /// still goes back.
    #[test]
    fn view_toggle_failure_keeps_the_view() {
        let mut a = app();
        a.handle(b"\x1bv");
        assert_eq!(a.focus_backs, 1);
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("couldn't set @sidebar_view"));
        assert_eq!(a.view.view, crate::bands::View::Spaces);
        assert_eq!(a.view.scope.name(), "all");
    }

    /// Option-Shift-V and a title click toggle the scope; the set fails
    /// here (no server), so the scope stays and the footer says why. Focus
    /// still goes back.
    #[test]
    fn scope_toggle_failure_keeps_the_scope() {
        let mut a = app();
        a.handle(b"\x1bV");
        assert_eq!(a.focus_backs, 1);
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("couldn't set @strip_scope"));
        assert_eq!(a.view.scope.name(), "all");
        // CSI v is not the toggle: plain typing.
        a.msg = None;
        a.handle(b"\x1b[v");
        assert_eq!(a.focus_backs, 2);
        assert!(a.msg.as_ref().is_none_or(|(m, _)| !m.contains("strip_scope")), "{:?}", a.msg);
        // The title is a toggle only once the scope is a thing.
        assert_eq!(a.shown.target(2, 0), None);
        a.view.scope.spaces = true;
        a.shown = layout(&a.view, 34, 30, &Opts::default());
        a.handle(b"\x1b[<0;3;1M\x1b[<0;3;1m");
        assert_eq!((a.last_act.clone(), a.focus_backs), (Some(Target::Scope), 3));
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("couldn't set @strip_scope"));
    }

    /// A dormant header's fold chip (its counts and `▸`): a left press keeps
    /// that space open (the view's next frame lists its agents, `▾`), a
    /// second one lets it fold again; the rest of the header is still the
    /// home. No tmux client needed (nothing moves).
    #[test]
    fn the_fold_chip_keeps_a_dormant_space_open() {
        let mut a = app();
        let old = (text::now() as i64 - 10 * 3600).to_string();
        let since = format!("{old} idle");
        a.core.snapshot = Snapshot::parse(&[
            row("main", 1, "@1", &[("state", "running"), ("summary", "Busy")]),
            row("naps", 1, "@2", &[("state", "idle"), ("summary", "Asleep one"), ("since", &since), ("thread_at", &old)]),
            row("naps", 2, "@3", &[("state", "idle"), ("summary", "Asleep two"), ("since", &since), ("thread_at", &old)]),
            "\x1fclient\x1f/dev/ttys999\x1f@1\x1fmain".into(),
        ].join("\n"));
        a.view = build_view(&mut a.core, Some("/dev/ttys999"), None).0;
        a.shown = layout(&a.view, 34, 30, &Opts::default());
        let lists = |a: &App| layout(&a.view, 34, 30, &Opts::default()).rows.iter().any(|r| r.text().contains("Asleep one"));
        assert!(!lists(&a), "dormant: folded");
        let y = a.shown.rows.iter().position(|r| r.targets.iter().any(|t| t.2 == Target::Fold("naps".into()))).expect("a fold chip");
        let x = a.shown.rows[y].text().chars().position(|c| c == '▸').unwrap();
        a.handle(format!("\x1b[<0;{};{}M", x + 1, y + 1).as_bytes());
        assert_eq!(a.last_act, Some(Target::Fold("naps".into())));
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("keeping naps open"));
        assert!(a.open.is_open("naps") && lists(&a));
        // Again (the chip now `▾`): it folds when quiet.
        a.shown = layout(&a.view, 34, 30, &Opts::default());
        let x = a.shown.rows[y].text().chars().position(|c| c == '▾').unwrap();
        a.handle(format!("\x1b[<0;{};{}M", x + 1, y + 1).as_bytes());
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("naps folds when quiet"));
        assert!(!a.open.is_open("naps") && !lists(&a));
        // A click on the header's name is still the home (here: no client).
        a.handle(format!("\x1b[<0;6;{}M", y + 1).as_bytes());
        assert_eq!(a.last_act, Some(Target::Session("naps".into())));
    }

    /// The cadence: the fast tick only with no notice fd, the safety net
    /// otherwise, working agents or not. The spinner's own wakeup exists
    /// only while the frame on screen draws one, at the next 125 ms step,
    /// and each step is the next spinner frame.
    #[test]
    fn cadence_and_the_spinner() {
        let mut a = app();
        assert_eq!(a.cadence(), TICK); // no notice fd: poll
        assert_eq!(a.spin_due(Instant::now()), None); // nothing on screen spins
        let snap = Snapshot::parse(&[row("main", 1, "@1", &[("state", "running"), ("summary", "Busy")]),
            "\x1fclient\x1f/dev/ttys999\x1f@2\x1fmain".into(), row("main", 2, "@2", &[])].join("\n"));
        let c = crate::collate::Collator::new("C");
        let args = BuildArgs { client: Some("/dev/ttys999"), now: 0.0, collator: &c, git: None, log: vec![], watcher_age: None };
        a.view = ViewModel::build(&snap, args);
        a.shown = layout(&a.view, 34, 30, &Opts::default());
        assert!(a.shown.spin);
        let now = a.started + Duration::from_millis(300);
        assert_eq!(a.spin_at(now), 2);
        assert_eq!(a.spin_due(now), Some(a.started + Duration::from_millis(375)));
        let frame = |spin| layout(&a.view, 34, 30, &Opts { spin, ..Opts::default() });
        let (f0, f1) = (frame(0), frame(1));
        let y = f0.rows.iter().position(|r| r.text().contains("Busy")).unwrap();
        assert!(f0.rows[y].text().contains("⠋ working") && f1.rows[y].text().contains("⠙ working"));
        // Only the spinner changed.
        let diff: Vec<usize> = (0..f0.rows.len()).filter(|&k| f0.rows[k] != f1.rows[k]).collect();
        assert_eq!(diff, [y]);
        a.notices = Notices::register(&[format!("com.mackhaymond.agent-ui.test.{}.cad", std::process::id())]);
        if a.notices.fd().is_some() {
            assert_eq!(a.cadence(), FALLBACK);
        }
        // Idle again: no spinner, no wakeup.
        let snap = Snapshot::parse(&[row("main", 1, "@1", &[("state", "idle"), ("summary", "Busy")])].join("\n"));
        let args = BuildArgs { client: None, now: 0.0, collator: &c, git: None, log: vec![], watcher_age: None };
        a.view = ViewModel::build(&snap, args);
        a.shown = layout(&a.view, 34, 30, &Opts::default());
        assert_eq!((a.shown.spin, a.spin_due(now)), (false, None));
    }

    /// The loop's side of the key-table poll: nothing read while the poll is
    /// idle or not yet due; a due read that fails (no client here) refreshes
    /// once, which sees no table and stops it: no further reads.
    #[test]
    fn the_key_table_poll_reads_only_when_due() {
        let mut a = app();
        let t0 = Instant::now();
        a.poll_key_table(t0);
        assert_eq!((a.key_reads, a.keypoll.polling()), (0, false));
        a.keypoll.seen("prefix", t0);
        a.poll_key_table(t0);
        assert_eq!(a.key_reads, 0); // not due yet
        let due = a.keypoll.due().unwrap();
        a.poll_key_table(due);
        assert_eq!((a.key_reads, a.keypoll.polling()), (1, false));
        a.poll_key_table(due + Duration::from_secs(1));
        assert_eq!(a.key_reads, 1);
    }

    /// A snapshot whose one client row (`/dev/ttys999`) sits on `win`, with
    /// the width mode's fields: the window's pin, and its wide flag.
    fn mode_snap(win: &str, pin: &str, wide: bool) -> Snapshot {
        let mut st = vec![String::new(); crate::tmux::STATUS_FORMATS.len()];
        st[37] = pin.to_string();
        st[38] = if wide { "1".into() } else { String::new() };
        let head = ["", "client", "/dev/ttys999", win, "main", "", "", "", "4242"].map(String::from);
        Snapshot::parse(&head.into_iter().chain(st).collect::<Vec<_>>().join("\x1f"))
    }

    /// The width mode follows the client's window AT ONCE, on every read
    /// that sees a change: a hop (each one of a fast burst too), a pin on
    /// the same window. Each switch redraws in full and queues the user var
    /// once; a read that wants the mode shown changes nothing; no client
    /// row changes nothing.
    #[test]
    fn the_width_mode_follows_the_client_at_once() {
        use mode::Mode;
        let mut a = app();
        a.link.client = Some("/dev/ttys999".into());
        // As `live` leaves it: `full` written at start.
        a.mode_sent = Some(Mode::Full);
        let state = |a: &App| (a.mode, a.mode_out.clone(), a.force);
        let switched = |m: Mode| (m, Some(wezterm::mode_var(m)), true);
        // (The draw writes the var and clears the force.)
        let drawn = |a: &mut App| {
            a.mode_out = None;
            a.force = false;
        };
        let see = |a: &mut App, w: &str, pin: &str, wide: bool| {
            a.core.snapshot = mode_snap(w, pin, wide);
            a.follow_mode();
        };
        // The first refresh: a plain window, full, as written: nothing to say.
        see(&mut a, "@1", "", false);
        assert_eq!(state(&a), (Mode::Full, None, false));
        // ⌥W to a PDF window: at once.
        see(&mut a, "@2", "", true);
        assert_eq!(state(&a), switched(Mode::Compact));
        drawn(&mut a);
        // Another PDF window: compact already, nothing to say.
        see(&mut a, "@5", "", true);
        assert_eq!(state(&a), (Mode::Compact, None, false));
        // A fast burst: every hop that changes the mode switches at once.
        for (w, pin, wide, m) in [("@3", "rail", false, Mode::Rail), ("@4", "", false, Mode::Full), ("@5", "", true, Mode::Compact)] {
            see(&mut a, w, pin, wide);
            assert_eq!(state(&a), switched(m), "{w}");
            drawn(&mut a);
        }
        // ⌘⇧B pins rail on this window: at once.
        see(&mut a, "@5", "rail", true);
        assert_eq!(state(&a), switched(Mode::Rail));
        drawn(&mut a);
        // The same read again (an agent's state moved): nothing.
        see(&mut a, "@5", "rail", true);
        assert_eq!(state(&a), (Mode::Rail, None, false));
        // No client row (suspended, unresolved): the mode stays.
        a.core.snapshot = Snapshot::parse(&row("main", 1, "@1", &[]));
        a.follow_mode();
        assert_eq!(state(&a), (Mode::Rail, None, false));
    }

    /// The focus notice's probe: with no resolved client it reads nothing
    /// and changes nothing; with a client tmux doesn't know (no server on
    /// the test socket, or another client answering) the mode stays.
    #[test]
    fn the_probe_changes_nothing_without_an_answer() {
        use mode::Mode;
        let mut a = app();
        a.mode_sent = Some(Mode::Full);
        a.probe_mode();
        assert_eq!((a.mode, a.mode_out.clone(), a.force), (Mode::Full, None, false));
        a.link.client = Some("/dev/ttys999".into());
        a.probe_mode();
        assert_eq!((a.mode, a.mode_out.clone(), a.force), (Mode::Full, None, false));
    }

    /// The probe's success path: its answer applies the mode at once and
    /// queues the var once; the refresh that follows (its snapshot showing
    /// the same window) agrees and changes nothing, no second var. An
    /// answer for another client changes nothing.
    #[test]
    fn the_probe_switches_and_the_refresh_agrees() {
        use mode::Mode;
        let mut a = app();
        let tty = "/dev/ttys999";
        a.link.client = Some(tty.into());
        a.mode_sent = Some(Mode::Full);
        a.core.snapshot = mode_snap("@1", "", false);
        a.follow_mode();
        assert_eq!((a.mode, a.mode_out.clone(), a.force), (Mode::Full, None, false));
        // tmux answered for another client: nothing.
        a.take_probe("@2\x1f\x1f/dev/ttys1\x1f1\x1f$1\x1f$1\n", tty);
        assert_eq!((a.mode, a.mode_out.clone(), a.force), (Mode::Full, None, false));
        // Our tty, but another session's window (tmux's best session, not
        // the client's): nothing.
        a.take_probe("@2\x1f\x1f/dev/ttys999\x1f1\x1f$3\x1f$1\n", tty);
        assert_eq!((a.mode, a.mode_out.clone(), a.force), (Mode::Full, None, false));
        // ⌥W to a PDF window: the focus notice's probe switches at once.
        a.take_probe("@2\x1f\x1f/dev/ttys999\x1f1\x1f$1\x1f$1\n", tty);
        assert_eq!((a.mode, a.mode_out.clone(), a.force), (Mode::Compact, Some(wezterm::mode_var(Mode::Compact)), true));
        // (The draw writes it and clears the force.)
        a.mode_out = None;
        a.force = false;
        // The debounced refresh's snapshot: the same window, nothing more.
        a.core.snapshot = mode_snap("@2", "", true);
        a.follow_mode();
        assert_eq!((a.mode, a.mode_out.clone(), a.force), (Mode::Compact, None, false));
        assert_eq!(a.mode_sent, Some(Mode::Compact));
    }

    /// The first refresh switches at once, wherever the client is; the var
    /// is queued only when it says something new.
    #[test]
    fn the_first_refresh_switches_at_once() {
        use mode::Mode;
        let mut a = app();
        a.link.client = Some("/dev/ttys999".into());
        a.mode_sent = Some(Mode::Full);
        a.core.snapshot = mode_snap("@7", "", true);
        a.follow_mode();
        assert_eq!((a.mode, a.mode_out.clone(), a.force), (Mode::Compact, Some(wezterm::mode_var(Mode::Compact)), true));
        // Applied again (nothing moved): nothing new to say.
        a.mode_out = None;
        a.apply_mode(Mode::Compact);
        assert_eq!(a.mode_out, None);
    }

    /// `--once`'s mode without `--mode`: `--client`'s window's, else full.
    #[test]
    fn once_takes_the_clients_mode() {
        use mode::Mode;
        let snap = mode_snap("@7", "rail", false);
        assert_eq!(once_mode(&snap, Some("/dev/ttys999")), Mode::Rail);
        assert_eq!(once_mode(&mode_snap("@7", "", true), Some("/dev/ttys999")), Mode::Compact);
        assert_eq!(once_mode(&snap, Some("/dev/ttys1")), Mode::Full);
        assert_eq!(once_mode(&snap, None), Mode::Full);
    }

    /// The client process: a pid seen, then unlisted, ends the sidebar only
    /// once the process is dead. tmux 3.7 drops suspended (prefix C-z) and
    /// locked clients from list-clients while they live: those stay. A
    /// failed (empty) snapshot proves nothing; a client never seen never
    /// ends the sidebar.
    #[test]
    fn a_vanished_client_ends_the_sidebar() {
        let listed = |pid: u32| {
            Snapshot::parse(&[row("main", 1, "@1", &[]), format!("\x1fclient\x1f/dev/ttys999\x1f@1\x1fmain\x1f\x1f\x1f\x1f{pid}")].join("\n"))
        };
        let unlisted = || Snapshot::parse(&row("main", 1, "@1", &[]));
        // A live client (this test process) that drops out of the listing:
        // suspended or locked. Never gone.
        let mut a = app();
        a.link.client = Some("/dev/ttys999".into());
        let me = std::process::id();
        a.core.snapshot = listed(me);
        a.check_client();
        assert_eq!((a.gone, a.client_pid), (false, Some(me as i32)));
        for snap in [Snapshot::default(), unlisted(), unlisted()] {
            a.core.snapshot = snap;
            a.check_client();
            assert!(!a.gone);
        }
        // Back in the listing (resumed / unlocked): still watched, still here.
        a.core.snapshot = listed(me);
        a.check_client();
        assert!(!a.gone && a.watch.is_some());
        // A client that really exited: unlisted and dead → gone.
        let mut child = Command::new("/bin/sleep").arg("5").spawn().unwrap();
        let mut a = app();
        a.link.client = Some("/dev/ttys999".into());
        a.core.snapshot = listed(child.id());
        a.check_client();
        assert!(!a.gone);
        child.kill().unwrap();
        child.wait().unwrap();
        a.core.snapshot = unlisted();
        a.check_client();
        assert!(a.gone);
        // Never seen: never gone.
        let mut b = app();
        b.link.client = Some("/dev/ttys999".into());
        b.core.snapshot = Snapshot::parse(&row("main", 1, "@1", &[]));
        b.check_client();
        assert!(!b.gone);
        // Alone in the tab (unpinned): gone.
        b.link.alone = true;
        b.check_client();
        assert!(b.gone);
    }

    /// `@space_home` windows: never an agent row (even the client's, with
    /// `@spaces` off, the classic rule) and never counted, whatever they carry.
    #[test]
    fn home_windows_never_show() {
        let mut a = app();
        a.core.snapshot = Snapshot::parse(&[
            row("main", 0, "@9", &[("home", "1"), ("state", "running"), ("summary", "Home")]),
            row("main", 1, "@1", &[("state", "idle"), ("summary", "Agent")]),
            "\x1fclient\x1f/dev/ttys999\x1f@9\x1fmain".into(),
        ].join("\n"));
        hide_homes(&mut a.core.snapshot);
        for scope in ["", "all", "space"] {
            a.core.snapshot.clients[0].strip_scope = scope.into();
            let v = build_view(&mut a.core, Some("/dev/ttys999"), None).0;
            assert_eq!(v.counts.total(), 1, "{scope}");
            assert!(v.agents().all(|x| x.window_id != "@9"), "{scope}");
            let f = layout(&v, 34, 30, &Opts::default());
            assert!(!f.rows.iter().any(|r| r.text().contains("Home") || r.text().contains("zsh")), "{scope}");
            // Its space is still the client's.
            assert!(v.spaces.iter().any(|s| s.name == "main" && s.is_current));
        }
    }

    /// The sidebar and the agents menu assign the SAME letters from the same
    /// snapshot (one shared function, `letters::of_view`): unique across
    /// agents AND shells (one pool, each space's agents then its shells),
    /// home windows never lettered, a duplicate going to the lower window
    /// id, a parked window's stale claim unset. The writes are the menu's, sent
    /// once, and never again once tmux shows them.
    #[test]
    fn letters_are_shared_with_the_menu_and_persisted_once() {
        let cl = "/dev/ttys999";
        let raw = Snapshot::parse(&[
            row("main", 0, "@9", &[("home", "1"), ("state", "running")]),
            row("main", 1, "@1", &[("state", "idle"), ("key", "s")]),
            row("main", 2, "@2", &[("state", "running")]),
            row("main", 3, "@6", &[]),
            row("work", 1, "@3", &[("state", "needs-input")]),
            row("work", 2, "@4", &[("state", "idle"), ("key", "s")]),
            row("stash", 1, "@5", &[("state", "idle"), ("key", "a")]),
            // (@spaces on: shells are lettered too.)
            format!("\x1fclient\x1f{cl}\x1f@2\x1fmain\x1fon\x1f\x1f"),
        ].join("\n"));
        let menu = crate::menu::rows::Data::build(&raw, Some(cl), 0.0, &crate::collate::Collator::new("C"), None, None);
        let mut a = app();
        a.core.snapshot = raw.clone();
        hide_homes(&mut a.core.snapshot);
        let mut keys = KeyMemo::default();
        let (v, writes) = build_view(&mut a.core, Some(cl), Some(&mut keys));
        let got: Vec<(String, Option<crate::menu::letters::Letter>)> = v.agents().map(|x| (x.window_id.clone(), x.letter)).collect();
        assert_eq!(got, [("@1".into(), Some('s'.into())), ("@2".into(), Some('a'.into())), ("@3".into(), Some('d'.into())), ("@4".into(), Some('f'.into()))]);
        for (id, l) in &got {
            assert_eq!(*l, menu.letter(id), "{id}: the menu agrees");
        }
        // main's shell: its letter from the same pool, after every agent.
        let shell = v.spaces.iter().flat_map(|s| s.plain.iter()).find(|x| x.window_id == "@6").map(|x| x.letter);
        assert_eq!((shell, menu.letter("@6")), (Some(Some('g'.into())), Some('g'.into())));
        assert_eq!((menu.letter("@9"), menu.letter("@5")), (None, None));
        // NEEDS YOU cards carry the same letter.
        assert_eq!(v.needs.iter().map(|n| n.agent.letter).collect::<Vec<_>>(), [Some('d'.into())]);
        let want: Vec<KeyWrite> =
            vec![("@2".into(), Some('a'.into())), ("@3".into(), Some('d'.into())), ("@4".into(), Some('f'.into())), ("@6".into(), Some('g'.into())), ("@5".into(), None)];
        assert_eq!((&writes, &menu.key_writes), (&want, &want));
        // Idempotent: the same snapshot again sends nothing (in flight)...
        assert!(build_view(&mut a.core, Some(cl), Some(&mut keys)).1.is_empty());
        // ...and once tmux shows the writes, nothing either, the memo settled.
        for w in a.core.snapshot.windows.iter_mut() {
            if let Some((_, k)) = want.iter().find(|(id, _)| *id == w.id) {
                w.key = k.map(|k| k.to_string()).unwrap_or_default();
            }
        }
        let (v2, again) = build_view(&mut a.core, Some(cl), Some(&mut keys));
        assert!(again.is_empty() && keys.is_empty());
        assert_eq!(v2.agents().map(|x| x.letter).collect::<Vec<_>>(), [Some('s'.into()), Some('a'.into()), Some('d'.into()), Some('f'.into())]);
        // `--once` (no memo) computes them but returns nothing to send.
        assert!(build_view(&mut a.core, Some(cl), None).1.is_empty());
    }

    /// A left click on a toast card dismisses THAT toast in this sidebar
    /// only (no tmux call; focus still goes back); a newer toast shows
    /// again. While cards are on screen the loop wakes at the earliest
    /// deadline, and only then. The dismissals are bounded and forget the
    /// toasts `@toast` no longer holds.
    #[test]
    fn a_click_dismisses_the_toast_here() {
        use status::{Kind, Toast};
        let mut a = app();
        let t0 = (text::now() * 1000.0) as i64;
        let toast = |seq: u64, at_ms: i64, ttl: f64| Toast {
            seq,
            at_ms,
            kind: Kind::Ok,
            ttl,
            client: String::new(),
            text: format!("parked {seq}"),
            title: None,
            action: None,
        };
        let seqs = |a: &App| a.shown_bar().toasts.iter().map(|t| t.seq).collect::<Vec<_>>();
        let left = |a: &App| a.toast_due(Instant::now()).expect("a wakeup").saturating_duration_since(Instant::now());
        a.bar.toasts = vec![toast(3, t0, 60.0)];
        let frame = |a: &App| layout(&a.view, 34, 30, &Opts { bar: a.shown_bar(), now: Some(text::now()), ..Opts::default() });
        a.shown = frame(&a);
        // One card (its title row, one line of text) and the blank row under it.
        assert_eq!(a.shown.toast, 0..3);
        let l = left(&a);
        assert!(l > Duration::from_secs(55) && l <= Duration::from_secs(61), "{l:?}");
        a.handle(b"\x1b[<0;5;2M\x1b[<0;5;2m");
        assert_eq!((a.focus_backs, a.last_act.clone(), a.dismissed.clone()), (1, Some(Target::Toast((3, t0))), vec![(3, t0)]));
        assert_eq!(a.toast_ran, None, "no action: a dismissal only");
        a.shown = frame(&a);
        assert!(a.shown.toast.is_empty() && seqs(&a).is_empty() && a.toast_due(Instant::now()).is_none());
        assert_eq!(a.bar.toasts.len(), 1, "only the drawing forgets it");
        // A newer one: shown at once, the dismissed one still not.
        a.bar.toasts = vec![toast(3, t0, 60.0), toast(4, t0 + 1, 60.0)];
        a.shown = frame(&a);
        assert_eq!((a.shown.toast.clone(), seqs(&a)), (0..3, vec![4]));
        // Two racing posts that took the same seq: dismissing one never
        // hides the other.
        a.dismissed = vec![(4, t0 + 1)];
        a.bar.toasts = vec![toast(4, t0 + 3, 60.0)];
        a.shown = frame(&a);
        assert_eq!(a.shown.toast, 0..3);
        // Stacked, oldest on top: the wakeup is the earliest deadline; a
        // click on the second card dismisses that one alone.
        a.dismissed.clear();
        a.bar.toasts = vec![toast(5, t0, 60.0), toast(6, t0 + 5, 20.0)];
        a.shown = frame(&a);
        assert_eq!(a.shown.toast, 0..6);
        let l = left(&a);
        // (Earliest deadline = the 20 s card's, t0 + 5 ms + 20 s: whatever
        // ran since t0 eats into it, so the floor leaves a second of slack.)
        assert!(l > Duration::from_secs(19) && l <= Duration::from_secs(21), "{l:?}");
        a.handle(b"\x1b[<0;20;5M\x1b[<0;20;5m");
        assert_eq!((a.focus_backs, a.dismissed.clone()), (2, vec![(6, t0 + 5)]));
        a.shown = frame(&a);
        assert_eq!((a.shown.toast.clone(), seqs(&a)), (0..3, vec![5]));
        // A refresh forgets the dismissals of toasts gone from `@toast`, as
        // the snapshot read it: not on a failed snapshot (no client row),
        // not while the bar's filtered list is empty (a client briefly
        // unresolved); only when the option itself no longer holds it.
        let snap_with = |raw: &str| {
            let mut st = vec![String::new(); crate::tmux::STATUS_FORMATS.len()];
            st[29] = raw.to_string();
            let head = ["", "client", "/dev/ttys999", "@2", "main", "", "", "", "4242"].map(String::from);
            Snapshot::parse(&head.into_iter().chain(st).collect::<Vec<_>>().join("\x1f"))
        };
        a.bar.toasts = vec![];
        a.core.snapshot = Snapshot::parse("");
        a.forget_gone_toasts();
        assert_eq!(a.dismissed, vec![(6, t0 + 5)], "a failed snapshot forgets nothing");
        a.core.snapshot = snap_with(&format!("5\t{t0}\tok\t60\t\tparked 5\u{1e}6\t{}\tok\t20\t/dev/ttys001\tparked 6", t0 + 5));
        a.forget_gone_toasts();
        assert_eq!(a.dismissed, vec![(6, t0 + 5)], "still held (for another client): kept");
        a.core.snapshot = snap_with(&format!("5\t{t0}\tok\t60\t\tparked 5"));
        a.forget_gone_toasts();
        assert!(a.dismissed.is_empty());
        for i in 0..20 {
            a.dismiss((i, 0));
        }
        a.dismiss((19, 0));
        assert_eq!((a.dismissed.len(), a.dismissed.last()), (DISMISSED_MAX, Some(&(19, 0))));
        // Expired: the wakeup is now (to draw it away), then none.
        a.dismissed.clear();
        a.bar.toasts = vec![toast(7, t0 - 61_000, 60.0)];
        a.shown.toast_until = Some(((text::now() - 1.0) * 1000.0) as i64);
        let now = Instant::now();
        assert!(a.toast_due(now).unwrap() <= now + Duration::from_millis(5));
        a.shown = frame(&a);
        assert_eq!((a.shown.toast.clone(), a.toast_due(now)), (0..0, None));
    }

    /// A toast with a click action (`notify.sh -a`, e.g. review-nudge.sh's
    /// "Review agents"): a click runs it through `run-shell -b` (silenced,
    /// [`status::run_command`]) with this sidebar's client in place of
    /// `{client}` (the line recorded; the server is missing here, so nothing
    /// runs), then dismisses it here. Its card is a guarded target (it
    /// opens a popup, and toasts land unannounced): a click on one that only
    /// just arrived under the pointer does nothing; a toast with no action
    /// stays unguarded. Its title ends in ` ›`.
    #[test]
    fn a_click_on_an_actionable_toast_runs_it() {
        use status::{Kind, Toast};
        let mut a = app();
        a.link.client = Some("/dev/ttys999".into());
        let t0 = (text::now() * 1000.0) as i64;
        let review = Toast {
            seq: 9,
            at_ms: t0,
            kind: Kind::Info,
            ttl: 45.0,
            client: String::new(),
            text: "9 agents idle 8h+".into(),
            title: Some("Review agents".into()),
            action: Some("'/s/review.sh' open {client}".into()),
        };
        a.bar.toasts = vec![review.clone()];
        let frame = |a: &App| layout(&a.view, 34, 30, &Opts { bar: a.shown_bar(), now: Some(text::now()), ..Opts::default() });
        let f = frame(&a);
        assert!(f.rows[1].text().contains("Review agents ›"), "{:?}", f.rows[1].text());
        assert!(a.guarded_here(&Target::Toast(review.id())) && !guarded(&Target::Toast(review.id())));
        // Only just drawn: not trusted yet.
        a.show(f, Instant::now());
        a.handle(b"\x1b[<0;5;2M\x1b[<0;5;2m");
        assert_eq!((a.last_act.clone(), a.toast_ran.clone(), a.dismissed.clone()), (None, None, vec![]));
        // Settled: runs, then dismissed here.
        a.arrivals = Default::default();
        a.show(frame(&a), Instant::now() - crate::answer::SETTLE);
        a.handle(b"\x1b[<0;5;2M\x1b[<0;5;2m");
        let line = "'/s/review.sh' open '/dev/ttys999'";
        assert_eq!((a.last_act.clone(), a.toast_ran.as_deref(), a.dismissed.clone()),
            (Some(Target::Toast(review.id())), Some(line), vec![review.id()]));
        assert_eq!(status::run_command(&[line.to_string()]),
            ["run-shell", "-b", "{ '/s/review.sh' open '/dev/ttys999'\n} </dev/null >/dev/null 2>&1; true"]);
        a.shown = frame(&a);
        assert!(a.shown.toast.is_empty());
        // A plain toast beside it is unguarded and only dismisses.
        let plain = Toast { seq: 10, at_ms: t0 + 1, action: None, title: None, ..review.clone() };
        assert!(!a.guarded_here(&Target::Toast(plain.id())));
        a.toast_ran = None;
        a.bar.toasts = vec![plain.clone()];
        a.show(frame(&a), Instant::now());
        a.handle(b"\x1b[<0;5;2M\x1b[<0;5;2m");
        assert_eq!((a.toast_ran.clone(), a.dismissed.clone()), (None, vec![review.id(), plain.id()]));
    }

    /// A click on a settled pause banner (safe to close, ready) runs prefix
    /// P's resume half alone, `agent-pause.py resume <client>` through
    /// run-shell -b (the line unit-tested; the server is missing here, so
    /// nothing runs), never `toggle`; one still moving does nothing.
    /// A lifted rate-limited card's `⏎ resume` chip: a guarded target (a
    /// click on a chip new under the pointer does nothing) that runs
    /// `agent-pause.py limit-resume <win>` for that agent (the server is
    /// missing here, so nothing runs) and says so; the rest of the card goes
    /// to the window as before.
    #[test]
    fn a_lifted_limit_card_resumes_on_its_chip() {
        let mut a = app();
        let now = crate::text::now() as i64;
        a.link.client = Some("/dev/ttys999".into());
        a.core.snapshot = Snapshot::parse(&[
            row("main", 1, "@1", &[("state", "idle"), ("summary", "Here")]),
            row("main", 2, "@2", &[("state", "paused"), ("paused", "5"), ("summary", "Lifted one"),
                ("limit", &format!("{} five_hour {}", now - 60, now - 600)), ("limit_lifted", &now.to_string()),
                ("since", &format!("{} paused", now - 60))]),
            "\x1fclient\x1f/dev/ttys999\x1f@1\x1fmain".into(),
        ].join("\n"));
        a.view = build_view(&mut a.core, Some("/dev/ttys999"), None).0;
        let f = layout(&a.view, 34, 30, &Opts::default());
        let (x, y) = f.rows.iter().enumerate().find_map(|(y, r)| {
            r.targets.iter().find(|t| matches!(t.2, Target::LimitResume(_))).map(|t| (t.0, y as u16))
        }).unwrap_or_else(|| panic!("{:#?}", f.rows.iter().map(|r| r.text()).collect::<Vec<_>>()));
        let click = |x: u16, y: u16| format!("\x1b[<0;{};{}M\x1b[<0;{};{}m", x + 1, y + 1, x + 1, y + 1);
        // (A guarded target: trusted only once settled under the pointer.)
        assert!(guarded(&Target::LimitResume("@2".into())));
        a.show(f, Instant::now() - crate::answer::SETTLE);
        a.handle(click(x, y).as_bytes());
        assert_eq!(a.last_act, Some(Target::LimitResume("@2".into())));
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("resuming Lifted one…"));
        let script = a.actions.scripts.join("agent-pause.py");
        assert_eq!(a.actions.limit_resume_line("@2"), format!("{} 'limit-resume' '@2'", sh_quote(&script.to_string_lossy())));
    }

    #[test]
    fn a_settled_pause_banner_resumes_on_click() {
        let mut a = app();
        let frame = |a: &App| layout(&a.view, 34, 30, &Opts { pause: a.pause_phase.clone(), ..Opts::default() });
        // (Drawn long enough ago: the resume is a guarded target.)
        let settled = Instant::now() - crate::answer::SETTLE;
        a.pause_phase = Some(pause::Phase::Safe { labels: vec!["One".into()] });
        a.show(frame(&a), settled);
        a.handle(b"\x1b[<0;5;2M\x1b[<0;5;2m");
        assert_eq!(a.last_act, Some(Target::Resume));
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("no tmux client"));
        a.link.client = Some("/dev/ttys999".into());
        a.handle(b"\x1b[<0;5;1M\x1b[<0;5;1m");
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("resuming the paused agents…"));
        let script = a.actions.scripts.join("agent-pause.py");
        assert_eq!(a.actions.resume_line("/dev/ttys999"), format!("{} 'resume' '/dev/ttys999'", sh_quote(&script.to_string_lossy())));
        // Still stopping: the banner is no button.
        a.last_act = None;
        a.pause_phase = Some(pause::Phase::Stopping { stopped: 0, n: 1, working: vec!["One".into()], held: vec![] });
        a.show(frame(&a), settled);
        a.handle(b"\x1b[<0;5;1M\x1b[<0;5;1m");
        assert_eq!(a.last_act, None);
        // An agent whose PAUSE tmux-mcp holds: its row (under the banner's)
        // jumps to its tab, as its card would; a right press there parks
        // nothing.
        let held = pause::Held { label: "P0a".into(), window_id: "@1".into(), why: "the pane is in copy mode".into(), session: "main".into(), letter: Some('k'.into()) };
        let tab = Target::Held { win: "@1".into(), session: "main".into() };
        a.pause_phase = Some(pause::Phase::Stopping { stopped: 1, n: 2, working: vec![], held: vec![held] });
        a.show(frame(&a), settled);
        a.handle(b"\x1b[<0;5;1M\x1b[<0;5;1m");
        assert_eq!(a.last_act, None);
        assert_eq!(a.card_at(8, 1), None);
        a.handle(b"\x1b[<0;9;2M\x1b[<0;9;2m");
        assert_eq!(a.last_act, Some(tab.clone()));
        // The race: the agent stops, the banner settles, and its resume
        // row lands where the held row was. A click there just then was
        // aimed at the held row: it resumes nothing.
        a.last_act = None;
        a.pause_phase = Some(pause::Phase::Safe { labels: vec!["One".into(), "P0a".into()] });
        a.show(frame(&a), Instant::now());
        assert_eq!(a.shown.target(8, 1), Some(&Target::Resume));
        a.handle(b"\x1b[<0;9;2M\x1b[<0;9;2m");
        assert_eq!(a.last_act, None);
        assert_eq!(a.msg.as_ref().map(|(m, _)| m.as_str()), Some("that card just moved · click again"));
        // Likewise a held row that only just appeared.
        a.pause_phase = Some(pause::Phase::Stopping { stopped: 1, n: 2, working: vec![], held: a_held() });
        a.show(frame(&a), Instant::now());
        a.handle(b"\x1b[<0;9;2M\x1b[<0;9;2m");
        assert_eq!(a.last_act, None);
    }

    fn a_held() -> Vec<pause::Held> {
        vec![pause::Held { label: "P0a".into(), window_id: "@1".into(), session: "main".into(), ..Default::default() }]
    }

    /// The settled banner's void chip (docs/agent-pause.md "Dismiss and
    /// void"), confirmed: a first click only arms it ("void? click again");
    /// a second within [`VOID_ARM`] runs `agent-pause.py void <client>`
    /// through run-shell -b, as the resume runs (the line recorded; the
    /// server is missing here, so nothing runs). Both chips are guarded: a
    /// click on one that just arrived does nothing (so a double click never
    /// voids), and the armed one ignores clicks for [`VOID_FLOOR`] after
    /// arming (a re-arm starts that over). Armed, it reverts after
    /// [`VOID_ARM`] or once the phase or the pause (`paused_at`) changes;
    /// anywhere else on the banner still resumes.
    #[test]
    fn the_void_chip_arms_then_voids() {
        let mut a = app();
        a.link.client = Some("/dev/ttys999".into());
        let frame = |a: &App| layout(&a.view, 34, 30, &Opts { pause: a.pause_phase.clone(), void_armed: a.void_armed(Instant::now()), ..Opts::default() });
        let settled = Instant::now() - crate::answer::SETTLE;
        let click = |a: &mut App, t: Target| {
            // (SGR is 1-based.)
            let x = (0..34).find(|&x| a.shown.target(x, 0) == Some(&t)).unwrap_or_else(|| panic!("no {t:?}")) + 1;
            a.handle(format!("\x1b[<0;{x};1M\x1b[<0;{x};1m").as_bytes());
        };
        let msg = |a: &App| a.msg.as_ref().map(|(m, _)| m.clone()).unwrap_or_default();
        let safe = pause::Phase::Safe { labels: vec!["One".into()] };
        const AT: &str = "2026-10-21T18:00:00-07:00";
        a.pause_phase = Some(safe.clone());
        a.pause_stamp = Some(AT.into());
        // Only just drawn: the chip is not trusted yet.
        a.show(frame(&a), Instant::now());
        click(&mut a, Target::Void);
        assert!((a.last_act.clone(), a.void.is_none()) == (None, true), "{:?}", a.last_act);
        assert_eq!(msg(&a), "that card just moved · click again");
        // Settled: the first click arms it, nothing runs; the next frame
        // asks.
        a.arrivals = Default::default();
        a.show(frame(&a), settled);
        click(&mut a, Target::Void);
        assert_eq!((a.last_act.clone(), a.pause_ran.clone()), (Some(Target::Void), None));
        assert!(a.void_armed(Instant::now()));
        assert!(a.void_due(Instant::now()).is_some_and(|d| d <= Instant::now() + VOID_ARM + Duration::from_millis(5)));
        a.show(frame(&a), Instant::now());
        assert!(texts_of(&a.shown)[0].contains("✕ void?"), "{:#?}", texts_of(&a.shown));
        // A second click at once (a double click): the armed chip only just
        // arrived, so nothing voids, and it stays armed.
        a.last_act = None;
        click(&mut a, Target::VoidArmed);
        assert_eq!((a.last_act.clone(), a.pause_ran.clone()), (None, None));
        assert!(a.void_armed(Instant::now()));
        // Settled under the pointer, but within [`VOID_FLOOR`] of the
        // arming click: ignored, still armed.
        a.arrivals = Default::default();
        a.show(frame(&a), settled);
        click(&mut a, Target::VoidArmed);
        assert_eq!(a.pause_ran, None);
        assert!(a.void_armed(Instant::now()));
        // Past the floor (the clock injected): the void, exactly as the
        // resume runs.
        a.void.as_mut().unwrap().at = Instant::now() - VOID_FLOOR;
        click(&mut a, Target::VoidArmed);
        let script = a.actions.scripts.join("agent-pause.py");
        let line = format!("{} 'void' '/dev/ttys999'", sh_quote(&script.to_string_lossy()));
        assert_eq!(a.actions.void_line("/dev/ttys999"), line);
        assert_eq!((a.last_act.clone(), a.pause_ran.clone()), (Some(Target::VoidArmed), Some(line)));
        assert_eq!(msg(&a), "voiding the pause…");
        assert!(a.void.is_none() && !a.void_armed(Instant::now()));
        // Timed out (the clock injected): it reverts; a click on the armed
        // chip still on screen arms afresh, never voids, and its floor
        // starts over.
        let arm = |at: Instant, phase: &pause::Phase| Some(VoidArm { at, phase: phase.clone(), stamp: Some(AT.into()) });
        a.pause_ran = None;
        a.void = arm(Instant::now() - VOID_ARM, &safe);
        assert!(!a.void_armed(Instant::now()) && a.void_due(Instant::now()).is_none());
        a.void = arm(Instant::now() - VOID_ARM + Duration::from_millis(50), &safe);
        assert!(a.void_armed(Instant::now()));
        assert!(!a.void_armed(Instant::now() + Duration::from_millis(60)));
        a.void = arm(Instant::now() - VOID_ARM, &safe);
        assert!(texts_of(&frame(&a))[0].contains(" ✕  "), "{:#?}", texts_of(&frame(&a)));
        a.arrivals = Default::default();
        a.void = arm(Instant::now(), &safe);
        a.show(frame(&a), settled);
        a.void = arm(Instant::now() - VOID_ARM, &safe);
        click(&mut a, Target::VoidArmed);
        assert_eq!(a.pause_ran, None);
        assert!(a.void_armed(Instant::now()));
        assert!(a.void.as_ref().is_some_and(|v| v.at.elapsed() < VOID_FLOOR));
        click(&mut a, Target::VoidArmed);
        assert_eq!(a.pause_ran, None);
        // Armed on THIS pause (`paused_at`): another one (voided and paused
        // again, the same labels, so the same phase) disarms it.
        assert_eq!(a.void.as_ref().and_then(|v| v.stamp.clone()), Some(AT.to_string()));
        a.pause_stamp = Some("2026-10-21T19:00:00-07:00".into());
        assert!(!a.void_armed(Instant::now()));
        a.pause_stamp = Some(AT.into());
        assert!(a.void_armed(Instant::now()));
        // The phase changes (a wake: ready): disarmed, the chip quiet again.
        let ready = pause::Phase::Ready { labels: vec!["One".into()] };
        a.pause_phase = Some(ready.clone());
        assert!(!a.void_armed(Instant::now()));
        assert!(frame(&a).rows[0].targets.iter().any(|(_, _, t)| *t == Target::Void));
        // ... and a re-read drops it (here: no files, so no banner at all).
        a.check_pause();
        assert!(a.void.is_none() && a.pause_phase.is_none() && a.pause_stamp.is_none());
        // Ready has the chip too; a plain click anywhere else on the banner
        // resumes (and disarms).
        a.pause_phase = Some(ready);
        a.arrivals = Default::default();
        a.show(frame(&a), settled);
        click(&mut a, Target::Void);
        assert!(a.void_armed(Instant::now()));
        a.handle(b"\x1b[<0;5;2M\x1b[<0;5;2m");
        assert_eq!(a.last_act, Some(Target::Resume));
        assert_eq!(a.pause_ran, Some(a.actions.resume_line("/dev/ttys999")));
        assert!(a.void.is_none());
        // A banner still moving has no chip to click.
        a.pause_phase = Some(pause::Phase::Stopping { stopped: 0, n: 1, working: vec!["One".into()], held: vec![] });
        assert!(!frame(&a).rows.iter().any(|r| r.targets.iter().any(|(_, _, t)| matches!(t, Target::Void | Target::VoidArmed))));
    }

    /// The frame's rows as text.
    fn texts_of(f: &Frame) -> Vec<String> {
        f.rows.iter().map(Row::text).collect()
    }

    #[test]
    fn args_parse() {
        assert_eq!(parse_size("34x58"), Some((34, 58)));
        for bad in ["34", "x58", "0x5", "34x-1", "axb"] {
            assert_eq!(parse_size(bad), None, "{bad}");
        }
    }
}
