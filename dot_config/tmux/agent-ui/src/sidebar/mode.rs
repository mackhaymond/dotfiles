//! The sidebar's WIDTH MODE: full (the normal 34-ish columns), compact
//! (~14: letter cap, status, short name) or rail (~4: cap and status only).
//!
//! - **Auto.** A window that holds a WIDE VIEWER turns compact on by
//!   itself: any of its panes has the pane option `@pdfpane` (pdfpane.nvim's
//!   sixel PDF split) or `@sidebar_compact` (any other viewer that opts in)
//!   set to something true. Every other window is full. A viewer hidden
//!   with ⌥U (`@pdfpane_hidden`) does not count: the sidebar goes full
//!   while it is hidden and compact again when it comes back.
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
//! - **Width.** The sidebar does not resize itself: it tells WezTerm the mode
//!   it wants (OSC 1337 SetUserVar `agent_strip_mode`, [`crate::wezterm`]),
//!   and wezterm.lua's user-var-changed handler resizes its split. Every
//!   change applies AT ONCE, on the first read that sees it: a window hop,
//!   ⌘⇧B, a PDF opening or closing. No settle: a fast burst of hops may
//!   resize at each one (accepted: the switch must be instant). A read that
//!   wants the mode already shown changes nothing.
//! - **Read.** The snapshot's client row carries the client's current
//!   window's pin and wide flag ([`crate::tmux::Status::mode_pin`],
//!   [`crate::tmux::Status::wide`]): no extra tmux call per refresh. A
//!   focus notice is answered first by [`probe`]'s one `display-message`
//!   (the same fields as [`read_command`]), before the notice's debounced
//!   refresh, so the switch never waits for the debounce or the snapshot.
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

/// The one read: `display-message -p [-c <client> -t '<client>:']` of the
/// client's window id, its pin, the client's tty and its window's wide
/// flag, then the session the format ran in and the client's own session
/// (US-separated).
///
/// `-c` alone does NOT pick the window: with no `-t`, display-message
/// formats against the caller's pane, or (outside tmux, as the WezTerm
/// sidebar runs it) tmux's best session, the most recently active one, and
/// fills `#{client_tty}` from tmux's best client whatever `-c` names
/// (measured on tmux 3.8: after a `new-session -d`, the new session's
/// window came back with our tty). `-t '<tty>:'` targets the client's own
/// session, so the window, its pin and the tty are all the client's. A tty
/// that names no client exits 0 with every field empty, which
/// [`parse_read`] rejects (no window id). The tty and the two sessions are
/// still checked ([`Read::is_client`]).
pub fn read_command(client: Option<&str>) -> Vec<String> {
    let mut v: Vec<String> = vec!["display-message".into(), "-p".into()];
    if let Some(c) = client {
        v.extend(["-c".into(), c.to_string(), "-t".into(), format!("{c}:")]);
    }
    v.push(format!("#{{window_id}}{US}#{{{PIN_OPTION}}}{US}#{{client_tty}}{US}{WIDE_FORMAT}{US}#{{session_name}}{US}#{{client_session}}"));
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
    /// The session the format ran in (its name), and the answering
    /// client's own ("" when tmux had none). (tmux has no
    /// `client_session_id`: names, unique per server.)
    pub session: String,
    pub client_session: String,
}

impl Read {
    /// tmux answered for `client` itself, in its own session: the window
    /// is the one `client` shows.
    pub fn is_client(&self, client: &str) -> bool {
        self.tty == client && !self.session.is_empty() && self.session == self.client_session
    }
}

/// [`read_command`]'s output → what it read. None unless the window is an
/// id (`@N`).
pub fn parse_read(out: &str) -> Option<Read> {
    let line = out.lines().next()?;
    let mut p = line.split(US);
    let (win, pin) = (p.next()?, p.next()?);
    let mut next = || p.next().unwrap_or("").to_string();
    let (tty, wide, session, client_session) = (next(), next(), next(), next());
    win.starts_with('@').then(|| Read { window: win.into(), pin: Mode::parse(pin), tty, wide: wide.contains('1'), session, client_session })
}

/// The live sidebar's quick read on a focus notice: [`read_command`]`(Some(client))`'s
/// output → the mode the client's window shows ([`resolve`]). None unless
/// tmux answered for that very client in its own session
/// ([`Read::is_client`]) with a window id.
pub fn probe(out: &str, client: &str) -> Option<Mode> {
    let r = parse_read(out)?;
    r.is_client(client).then(|| resolve(r.pin, r.wide))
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
    let r = parse_read(&o.stdout).ok_or_else(|| format!("no window: {:?}", o.stdout.trim()))?;
    if let Some(c) = client.filter(|c| !r.is_client(c)) {
        return Err(format!("no client {c}"));
    }
    let Read { window: win, pin, wide, .. } = r;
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
        // (Not at once: a child that another test starts just then has a copy
        // of the dropped file, and with it the lock, until its exec.)
        assert!(lock_at(&path, Duration::from_secs(2)).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_read_and_the_write() {
        // A client given: `-t '<tty>:'` too, so the window is the client's
        // own session's, not the caller's or tmux's best session's.
        assert_eq!(read_command(Some("/dev/ttys3")), ["display-message", "-p", "-c", "/dev/ttys3", "-t", "/dev/ttys3:",
            &format!("#{{window_id}}\x1f#{{@sidebar_mode_pin}}\x1f#{{client_tty}}\x1f{WIDE_FORMAT}\x1f#{{session_name}}\x1f#{{client_session}}")]);
        assert_eq!(read_command(None).len(), 3);
        let read = |w: &str, pin, tty: &str, wide, s: &str, cs: &str| Some(Read { window: w.into(), pin, tty: tty.into(), wide, session: s.into(), client_session: cs.into() });
        assert_eq!(parse_read("@4\x1frail\x1f/dev/t\x1f1\x1f$1\x1f$1\n"), read("@4", Some(Mode::Rail), "/dev/t", true, "$1", "$1"));
        assert_eq!(parse_read("@4\x1f\x1f/dev/t\x1f\x1f$2\x1f$1\n"), read("@4", None, "/dev/t", false, "$2", "$1"));
        assert_eq!(parse_read("@4\x1fjunk\x1f\x1f11"), read("@4", None, "", true, "", ""));
        // Ours only for our tty in our own session.
        let r = parse_read("@4\x1f\x1f/dev/t\x1f\x1f$1\x1f$1").unwrap();
        assert!(r.is_client("/dev/t") && !r.is_client("/dev/u"));
        assert!(!parse_read("@4\x1f\x1f/dev/t\x1f\x1f$2\x1f$1").unwrap().is_client("/dev/t"));
        assert!(!parse_read("@4\x1f\x1f/dev/t\x1f").unwrap().is_client("/dev/t"));
        assert_eq!((parse_read(""), parse_read("\x1f\x1f\x1f")), (None, None));
        assert_eq!(pin_command("@4", Some(Mode::Rail)), ["set-option", "-wq", "-t", "@4", PIN_OPTION, "rail"]);
        assert_eq!(pin_command("@4", None), ["set-option", "-wqu", "-t", "@4", PIN_OPTION]);
    }

    /// A focus notice's quick read: the mode the client's window shows, and
    /// only when tmux answered for that client.
    #[test]
    fn the_probe_reads_the_clients_mode() {
        assert_eq!(probe("@4\x1f\x1f/dev/t\x1f1\x1f$1\x1f$1\n", "/dev/t"), Some(Mode::Compact));
        assert_eq!(probe("@4\x1f\x1f/dev/t\x1f\x1f$1\x1f$1\n", "/dev/t"), Some(Mode::Full));
        assert_eq!(probe("@4\x1frail\x1f/dev/t\x1f1\x1f$1\x1f$1\n", "/dev/t"), Some(Mode::Rail));
        // Another client answered (ours is gone): nothing.
        assert_eq!(probe("@4\x1f\x1f/dev/other\x1f1\x1f$1\x1f$1\n", "/dev/t"), None);
        // Our tty, but the window of a session that is not the client's
        // (tmux's best session, the caller's): nothing.
        assert_eq!(probe("@4\x1f\x1f/dev/t\x1f1\x1f$3\x1f$1\n", "/dev/t"), None);
        // An old tmux with no session fields: nothing rather than a guess.
        assert_eq!(probe("@4\x1f\x1f/dev/t\x1f1\n", "/dev/t"), None);
        assert_eq!((probe("", "/dev/t"), probe("no server\n", "/dev/t")), (None, None));
    }
}
