//! The sidebar's WIDTH MODE: full (the normal 34-ish columns), compact
//! (~14: letter cap, status, short name) or rail (~4: cap and status only).
//!
//! - **Auto.** A window that holds a WIDE VIEWER turns compact on by
//!   itself: any of its panes has the pane option `@pdfpane` (pdfpane.nvim's
//!   sixel PDF split) or `@sidebar_compact` (any other viewer that opts in)
//!   set to something true. Every other window is full.
//! - **Pin.** The window option [`PIN_OPTION`] (`full` / `compact` /
//!   `rail`) overrides auto for that window. ⌘⇧B (`agent-ui sidebar-mode
//!   cycle`) steps the client's window along full → compact → rail → full
//!   and pins it, and drops the pin instead whenever the step lands on what
//!   auto would show anyway ([`cycle_pin`]), so "back to normal" is never a
//!   pin of its own. The pin is a WINDOW option and must never be set
//!   globally (`-g`) or on a session: it is read through tmux's option
//!   inheritance (`#{@sidebar_mode_pin}` in the client's context), so a
//!   global or session value would pin every window without a pin of its
//!   own, and `auto` (which unsets the window's) could never drop it.
//!   ⌘⇧B within [`MODE_SETTLE`] of a hop cycles from the NEW window's mode
//!   (what it will show), not the one still on screen: accepted.
//! - **Width.** The sidebar does not resize itself: it tells WezTerm the mode
//!   it wants (OSC 1337 SetUserVar `agent_strip_mode`, [`crate::wezterm`]),
//!   and wezterm.lua's user-var-changed handler resizes its split. Every
//!   width change resizes the whole tmux client (nvim reflows, pdfpane
//!   re-renders its page), so a burst of window hops is one resize at the
//!   end, never one per hop ([`Follow`]).
//! - **Read.** The snapshot's client row carries the client's current
//!   window's pin and wide flag ([`crate::tmux::Status::mode_pin`],
//!   [`crate::tmux::Status::wide`]): no extra tmux call per refresh.
//!
//! ```text
//! agent-ui sidebar-mode <cycle|full|compact|rail|auto> [--client <tty>]
//! ```
//!
//! ⌘⇧B's command ([`run`]): ONE `display-message` reads the client's
//! window, its pin and its wideness; then one `set-option -w` (or `-wu`)
//! writes the new pin, and the focus notice wakes every sidebar at once.
//! The read-modify-write holds a file lock ([`lock_at`], at most
//! [`LOCK_WAIT`]), so a fast double ⌘⇧B is two steps, never one.
//! An explicit mode equal to what auto shows drops the pin instead; `auto`
//! always drops it.

use crate::sidebar::notice;
use crate::tmux::{Tmux, US, WIDE_FORMAT};
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// The window option that pins a window's mode.
pub const PIN_OPTION: &str = "@sidebar_mode_pin";

/// How long the client must stay on one window before a mode change that
/// the hop brought is applied: a burst of ⌥W hops is at most ONE resize,
/// at its end.
pub const MODE_SETTLE: Duration = Duration::from_millis(600);

/// One width mode, widest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Mode {
    #[default]
    Full,
    Compact,
    Rail,
}

impl Mode {
    /// Its word: the pin option's value and the user var's.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Full => "full",
            Mode::Compact => "compact",
            Mode::Rail => "rail",
        }
    }

    /// A word → its mode (surrounding whitespace ignored); None for
    /// anything else, "" included.
    pub fn parse(s: &str) -> Option<Mode> {
        match s.trim() {
            "full" => Some(Mode::Full),
            "compact" => Some(Mode::Compact),
            "rail" => Some(Mode::Rail),
            _ => None,
        }
    }

    /// ⌘⇧B's step: full → compact → rail → full.
    pub fn next(self) -> Mode {
        match self {
            Mode::Full => Mode::Compact,
            Mode::Compact => Mode::Rail,
            Mode::Rail => Mode::Full,
        }
    }
}

/// What auto shows for a window: compact while it holds a wide viewer.
pub fn auto(wide: bool) -> Mode {
    if wide {
        Mode::Compact
    } else {
        Mode::Full
    }
}

/// The mode a window shows: its pin, else [`auto`].
pub fn resolve(pin: Option<Mode>, wide: bool) -> Mode {
    pin.unwrap_or_else(|| auto(wide))
}

/// ⌘⇧B on a window with this pin and wideness → its NEW pin: the next mode
/// after the one it shows, pinned, or None (drop the pin) when that next
/// mode is what auto shows anyway.
pub fn cycle_pin(pin: Option<Mode>, wide: bool) -> Option<Mode> {
    let next = resolve(pin, wide).next();
    (next != auto(wide)).then_some(next)
}

/// The client's window as the last refresh saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    window: String,
    /// When the client was first seen on it (since this stay began).
    since: Instant,
    /// What it wants ([`resolve`]) as of the last refresh.
    want: Mode,
}

/// The sidebar's mode, following its client: which mode to show, and WHEN
/// to switch ([`Follow::see`] after each refresh, [`Follow::tick`] when
/// [`Follow::due`] comes). Pure: every instant is handed in.
///
/// - The first refresh applies at once.
/// - A hop (the client's window changed): nothing until the client has
///   stayed on one window [`MODE_SETTLE`]; then that window's mode, if it
///   still differs from the one shown. Hops back to where it started cost
///   nothing at all.
/// - Same window, its pin or wideness changed (⌘⇧B, a PDF opened or
///   closed): at once, settled or not.
#[derive(Debug, Clone, Default)]
pub struct Follow {
    /// The mode applied last (None before the first refresh).
    shown: Option<Mode>,
    seen: Option<Seen>,
}

impl Follow {
    /// The mode applied last, if any.
    pub fn shown(&self) -> Option<Mode> {
        self.shown
    }

    /// A refresh saw the client on `window`, which wants `want`, at `now`
    /// → the mode to apply now, if any (never the one already shown).
    pub fn see(&mut self, window: &str, want: Mode, now: Instant) -> Option<Mode> {
        let prev = self.seen.take();
        let (since, now_ok) = match &prev {
            // The first refresh: at once.
            _ if self.shown.is_none() => (now, true),
            // The same stay: settled, or its own pin / wideness moved.
            Some(p) if p.window == window => (p.since, p.want != want || now >= p.since + MODE_SETTLE),
            // A hop: the stay starts over.
            _ => (now, false),
        };
        self.seen = Some(Seen { window: window.to_string(), since, want });
        (now_ok && self.shown != Some(want)).then(|| self.apply(want))
    }

    /// When a settling stay comes due (the loop wakes then): only while the
    /// window seen wants another mode than the one shown.
    pub fn due(&self) -> Option<Instant> {
        let s = self.seen.as_ref().filter(|s| self.shown.is_some() && self.shown != Some(s.want))?;
        Some(s.since + MODE_SETTLE)
    }

    /// The loop woke at `now` (any reason): a stay that has settled since
    /// the last refresh → its mode, to apply now.
    pub fn tick(&mut self, now: Instant) -> Option<Mode> {
        let want = self.seen.as_ref().map(|s| s.want)?;
        (self.due().is_some_and(|d| now >= d)).then(|| self.apply(want))
    }

    fn apply(&mut self, m: Mode) -> Mode {
        self.shown = Some(m);
        m
    }
}

/// What `agent-ui sidebar-mode` was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// ⌘⇧B: the next mode ([`cycle_pin`]).
    Cycle,
    /// That mode, pinned (no pin when auto shows it anyway).
    Set(Mode),
    /// Drop the pin.
    Auto,
}

impl Ask {
    pub fn parse(s: &str) -> Option<Ask> {
        match s {
            "cycle" => Some(Ask::Cycle),
            "auto" => Some(Ask::Auto),
            _ => Mode::parse(s).filter(|_| s == s.trim()).map(Ask::Set),
        }
    }

    /// The window's new pin, from its pin and wideness now.
    pub fn new_pin(self, pin: Option<Mode>, wide: bool) -> Option<Mode> {
        match self {
            Ask::Cycle => cycle_pin(pin, wide),
            Ask::Set(m) => (m != auto(wide)).then_some(m),
            Ask::Auto => None,
        }
    }
}

const USAGE: &str = "usage: agent-ui sidebar-mode <cycle|full|compact|rail|auto> [--client <tty>]";

/// The one read: `display-message -p [-c <client>]` of the client's window
/// id, its pin, the client's tty and its window's wide flag (US-separated).
/// (tmux 3.7 answers a `-c` naming no client for its best client instead
/// of failing: the tty says which one answered.)
pub fn read_command(client: Option<&str>) -> Vec<String> {
    let mut v: Vec<String> = vec!["display-message".into(), "-p".into()];
    if let Some(c) = client {
        v.extend(["-c".into(), c.to_string()]);
    }
    v.push(format!("#{{window_id}}{US}#{{{PIN_OPTION}}}{US}#{{client_tty}}{US}{WIDE_FORMAT}"));
    v
}

/// What [`read_command`] read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    /// The client's current window (`@N`).
    pub window: String,
    pub pin: Option<Mode>,
    /// The client that answered ("" when tmux had none).
    pub tty: String,
    pub wide: bool,
}

/// [`read_command`]'s output → what it read. None unless the window is an
/// id (`@N`).
pub fn parse_read(out: &str) -> Option<Read> {
    let line = out.lines().next()?;
    let mut p = line.split(US);
    let (win, pin, tty, wide) = (p.next()?, p.next()?, p.next().unwrap_or(""), p.next().unwrap_or(""));
    win.starts_with('@').then(|| Read { window: win.into(), pin: Mode::parse(pin), tty: tty.into(), wide: wide.contains('1') })
}

/// Set (`-wq`) or drop (`-wqu`) window `win`'s pin.
pub fn pin_command(win: &str, pin: Option<Mode>) -> Vec<String> {
    match pin {
        Some(m) => ["set-option", "-wq", "-t", win, PIN_OPTION, m.name()].map(String::from).to_vec(),
        None => ["set-option", "-wqu", "-t", win, PIN_OPTION].map(String::from).to_vec(),
    }
}

/// How long [`set`] waits for another `sidebar-mode` to finish before it
/// goes on unlocked.
pub const LOCK_WAIT: Duration = Duration::from_secs(1);

/// The lock file that serializes [`set`]'s read-modify-write:
/// `$XDG_STATE_HOME/agent-ui/sidebar-mode.lock`, else
/// `~/.local/state/agent-ui/sidebar-mode.lock`.
pub fn lock_path() -> std::path::PathBuf {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    let base = env("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env("HOME").unwrap_or_default()).join(".local/state"));
    base.join("agent-ui/sidebar-mode.lock")
}

/// An exclusive lock (flock, `File::try_lock`) on `path`, retried every
/// 10 ms for at most `wait`; held until the file is dropped. None when it
/// could not be had in time (or the file not opened): the caller goes on
/// unlocked, so a stuck holder never wedges ⌘⇧B.
pub fn lock_at(path: &std::path::Path, wait: Duration) -> Option<std::fs::File> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).ok()?;
    let deadline = Instant::now() + wait;
    loop {
        match f.try_lock() {
            Ok(()) => return Some(f),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
}

/// Read, write the new pin, post the focus notice → the window and the
/// mode it now shows. A `client` tmux does not list: nothing is written.
///
/// The read-modify-write holds [`lock_path`]'s lock: a fast double ⌘⇧B is
/// two `run-shell -b` processes at once, and without it both would read
/// the same pin and one step would be lost. At most [`LOCK_WAIT`] spent
/// waiting; then unlocked.
pub fn set(tmux: &Tmux, ask: Ask, client: Option<&str>) -> Result<(String, Mode), String> {
    let _lock = lock_at(&lock_path(), LOCK_WAIT);
    let o = tmux.run(&read_command(client)).map_err(|e| format!("tmux: {e:?}"))?;
    if !o.ok() {
        return Err(format!("tmux: {}", o.stderr.trim()));
    }
    let Read { window: win, pin, tty, wide } = parse_read(&o.stdout).ok_or_else(|| format!("no window: {:?}", o.stdout.trim()))?;
    if let Some(c) = client.filter(|c| *c != tty) {
        return Err(format!("no client {c}"));
    }
    let new = ask.new_pin(pin, wide);
    if new != pin {
        let o = tmux.run(&pin_command(&win, new)).map_err(|e| format!("tmux: {e:?}"))?;
        if !o.ok() {
            return Err(format!("couldn't set {PIN_OPTION}: {}", o.stderr.trim()));
        }
    }
    // Every sidebar refreshes at once (its client row carries the pin).
    notice::post(&notice::names()[1]);
    Ok((win, resolve(new, wide)))
}

/// The arguments → (what was asked, `--client`): exactly one word, and
/// `--client` with a non-empty value; None for anything else.
pub fn parse_args(args: &[String]) -> Option<(Ask, Option<String>)> {
    let (mut ask, mut client) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--client" => client = Some(it.next().filter(|c| !c.is_empty())?.clone()),
            w if ask.is_none() => ask = Some(Ask::parse(w)?),
            _ => return None,
        }
    }
    Some((ask?, client))
}

/// `agent-ui sidebar-mode <cycle|full|compact|rail|auto> [--client <tty>]`:
/// silent on success (a `run-shell -b` binding); a failure says why on
/// stderr, status 1.
pub fn run(tmux: Tmux, args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let Some((ask, client)) = parse_args(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match set(&tmux, ask, client.as_deref()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("agent-ui sidebar-mode: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_round_trip() {
        for m in [Mode::Full, Mode::Compact, Mode::Rail] {
            assert_eq!(Mode::parse(m.name()), Some(m));
        }
        assert_eq!(Mode::parse(" rail\n"), Some(Mode::Rail));
        assert_eq!(Mode::parse(""), None);
        assert_eq!(Mode::parse("wide"), None);
    }

    #[test]
    fn resolve_prefers_the_pin() {
        assert_eq!(resolve(None, false), Mode::Full);
        assert_eq!(resolve(None, true), Mode::Compact);
        assert_eq!(resolve(Some(Mode::Rail), false), Mode::Rail);
        assert_eq!(resolve(Some(Mode::Full), true), Mode::Full);
    }

    #[test]
    fn the_cycle_drops_the_pin_back_at_auto() {
        // A plain window: compact, rail (pinned), then full = auto (unpinned).
        assert_eq!(cycle_pin(None, false), Some(Mode::Compact));
        assert_eq!(cycle_pin(Some(Mode::Compact), false), Some(Mode::Rail));
        assert_eq!(cycle_pin(Some(Mode::Rail), false), None);
        // A PDF window: rail, full (pinned), then compact = auto (unpinned).
        assert_eq!(cycle_pin(None, true), Some(Mode::Rail));
        assert_eq!(cycle_pin(Some(Mode::Rail), true), Some(Mode::Full));
        assert_eq!(cycle_pin(Some(Mode::Full), true), None);
    }

    fn ms(t0: Instant, n: u64) -> Instant {
        t0 + Duration::from_millis(n)
    }

    /// The first refresh applies at once; a refresh that changes nothing
    /// applies nothing and sets no deadline.
    #[test]
    fn the_first_refresh_applies_at_once() {
        let t0 = Instant::now();
        let mut f = Follow::default();
        assert_eq!((f.shown(), f.due()), (None, None));
        assert_eq!(f.see("@1", Mode::Compact, t0), Some(Mode::Compact));
        assert_eq!((f.shown(), f.due()), (Some(Mode::Compact), None));
        assert_eq!(f.see("@1", Mode::Compact, ms(t0, 10)), None);
        assert_eq!(f.tick(ms(t0, 5000)), None);
    }

    /// A burst of hops is ONE switch, MODE_SETTLE after the last hop, and
    /// only to the window it ends on; a refresh mid-stay never cuts it short.
    #[test]
    fn a_burst_of_hops_is_one_switch_at_its_end() {
        let t0 = Instant::now();
        let mut f = Follow::default();
        f.see("@1", Mode::Full, t0);
        // @2 (a PDF), @3 (rail pin), @4 (a PDF), 200 ms apart.
        assert_eq!(f.see("@2", Mode::Compact, ms(t0, 1000)), None);
        assert_eq!(f.due(), Some(ms(t0, 1600)));
        assert_eq!(f.see("@3", Mode::Rail, ms(t0, 1200)), None);
        assert_eq!(f.see("@4", Mode::Compact, ms(t0, 1400)), None);
        // The old deadline passes: nothing (the stay on @4 began at 1400).
        assert_eq!(f.tick(ms(t0, 1600)), None);
        assert_eq!(f.due(), Some(ms(t0, 2000)));
        // Another refresh on @4 mid-stay (an agent's state moved): still waiting.
        assert_eq!(f.see("@4", Mode::Compact, ms(t0, 1800)), None);
        assert_eq!(f.tick(ms(t0, 1999)), None);
        assert_eq!(f.tick(ms(t0, 2000)), Some(Mode::Compact));
        assert_eq!((f.shown(), f.due()), (Some(Mode::Compact), None));
        assert_eq!(f.tick(ms(t0, 3000)), None);
        // A refresh after the deadline, before any tick, applies too.
        assert_eq!(f.see("@1", Mode::Full, ms(t0, 4000)), None);
        assert_eq!(f.see("@1", Mode::Full, ms(t0, 4600)), Some(Mode::Full));
    }

    /// Hops that end where the mode already is cost nothing: no deadline,
    /// no switch.
    #[test]
    fn hops_back_to_the_same_mode_never_switch() {
        let t0 = Instant::now();
        let mut f = Follow::default();
        f.see("@1", Mode::Full, t0);
        assert_eq!(f.see("@2", Mode::Compact, ms(t0, 100)), None);
        assert!(f.due().is_some());
        assert_eq!(f.see("@5", Mode::Full, ms(t0, 200)), None);
        assert_eq!(f.due(), None);
        assert_eq!(f.tick(ms(t0, 10_000)), None);
        assert_eq!(f.shown(), Some(Mode::Full));
    }

    /// Same window, its pin or wideness changed (⌘⇧B, a PDF opened):
    /// at once, even mid-settle.
    #[test]
    fn a_change_on_the_same_window_applies_at_once() {
        let t0 = Instant::now();
        let mut f = Follow::default();
        f.see("@1", Mode::Full, t0);
        assert_eq!(f.see("@1", Mode::Compact, ms(t0, 5000)), Some(Mode::Compact));
        assert_eq!(f.see("@1", Mode::Rail, ms(t0, 5100)), Some(Mode::Rail));
        // A hop, then ⌘⇧B on the new window 100 ms later: at once.
        assert_eq!(f.see("@2", Mode::Full, ms(t0, 6000)), None);
        assert_eq!(f.see("@2", Mode::Compact, ms(t0, 6100)), Some(Mode::Compact));
        assert_eq!(f.due(), None);
        // A hop, then a change on that window back to what is shown: nothing.
        assert_eq!(f.see("@3", Mode::Full, ms(t0, 7000)), None);
        assert_eq!(f.see("@3", Mode::Compact, ms(t0, 7100)), None);
        assert_eq!(f.due(), None);
    }

    #[test]
    fn asks_and_their_pins() {
        assert_eq!(["cycle", "auto", "full", "compact", "rail"].map(Ask::parse),
            [Some(Ask::Cycle), Some(Ask::Auto), Some(Ask::Set(Mode::Full)), Some(Ask::Set(Mode::Compact)),
                Some(Ask::Set(Mode::Rail))]);
        assert_eq!((Ask::parse(""), Ask::parse("wide"), Ask::parse(" rail")), (None, None, None));
        // An explicit mode is pinned unless auto shows it anyway.
        assert_eq!(Ask::Set(Mode::Full).new_pin(Some(Mode::Rail), false), None);
        assert_eq!(Ask::Set(Mode::Full).new_pin(None, true), Some(Mode::Full));
        assert_eq!(Ask::Set(Mode::Compact).new_pin(None, true), None);
        assert_eq!(Ask::Set(Mode::Rail).new_pin(None, true), Some(Mode::Rail));
        assert_eq!(Ask::Auto.new_pin(Some(Mode::Rail), true), None);
        assert_eq!(Ask::Cycle.new_pin(None, false), Some(Mode::Compact));
        let a = |v: &[&str]| parse_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["cycle", "--client", "/dev/ttys3"]), Some((Ask::Cycle, Some("/dev/ttys3".into()))));
        assert_eq!(a(&["--client", "/dev/ttys3", "rail"]), Some((Ask::Set(Mode::Rail), Some("/dev/ttys3".into()))));
        assert_eq!(a(&["auto"]), Some((Ask::Auto, None)));
        for bad in [&[][..], &["cycle", "rail"], &["cycle", "--client"], &["cycle", "--client", ""], &["wide"]] {
            assert_eq!(a(bad), None, "{bad:?}");
        }
    }

    /// The lock: one holder at a time; a second waits at most its bound,
    /// then gets None (and goes on unlocked); free again once dropped.
    #[test]
    fn the_lock_serializes_and_never_blocks_long() {
        let dir = std::env::temp_dir().join(format!("agentui-mode-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("state/sidebar-mode.lock");
        let held = lock_at(&path, Duration::ZERO).expect("the first lock");
        let t = Instant::now();
        assert!(lock_at(&path, Duration::from_millis(80)).is_none());
        let waited = t.elapsed();
        assert!(waited >= Duration::from_millis(80) && waited < Duration::from_millis(600), "{waited:?}");
        // Released by a holder that lets go meanwhile: the waiter gets it.
        let p2 = path.clone();
        let waiter = std::thread::spawn(move || lock_at(&p2, Duration::from_secs(2)).is_some());
        std::thread::sleep(Duration::from_millis(30));
        drop(held);
        assert!(waiter.join().unwrap());
        assert!(lock_at(&path, Duration::ZERO).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_read_and_the_write() {
        assert_eq!(read_command(Some("/dev/ttys3")), ["display-message", "-p", "-c", "/dev/ttys3",
            &format!("#{{window_id}}\x1f#{{@sidebar_mode_pin}}\x1f#{{client_tty}}\x1f{WIDE_FORMAT}")]);
        assert_eq!(read_command(None).len(), 3);
        let read = |w: &str, pin, tty: &str, wide| Some(Read { window: w.into(), pin, tty: tty.into(), wide });
        assert_eq!(parse_read("@4\x1frail\x1f/dev/t\x1f1\n"), read("@4", Some(Mode::Rail), "/dev/t", true));
        assert_eq!(parse_read("@4\x1f\x1f/dev/t\x1f\n"), read("@4", None, "/dev/t", false));
        assert_eq!(parse_read("@4\x1fjunk\x1f\x1f11"), read("@4", None, "", true));
        assert_eq!((parse_read(""), parse_read("\x1f\x1f\x1f")), (None, None));
        assert_eq!(pin_command("@4", Some(Mode::Rail)), ["set-option", "-wq", "-t", "@4", PIN_OPTION, "rail"]);
        assert_eq!(pin_command("@4", None), ["set-option", "-wqu", "-t", "@4", PIN_OPTION]);
    }
}
