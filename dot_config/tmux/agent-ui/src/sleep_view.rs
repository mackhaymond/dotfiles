//! `agent-ui sleep-view`: what a SLEEPING agent tab shows (agent sleep,
//! contract item 6). agent-sleep.sh ends the agent process and types
//! ` agent-ui sleep-view --record <sid>.json && touch <sid>.json.woke && cd … && claude
//! --resume …` into the pane's shell: this viewer holds the pane until Mack
//! wakes it, and its exit 0 is the wake (the shell goes on into the resume).
//!
//! ```text
//! agent-ui sleep-view --record <path> [--once WxH [--plain]]
//! ```
//!
//! The pane shows the agent's last screen (the record's `snapshot`, a
//! `capture-pane -e -p` dump) in its OWN colours inside a solid, bright band
//! ([`BAND`]) all the way round: the border, not a fade, says it is asleep
//! (Mack, 2026-12-16: not greyed out, "some very obvious border"). The band's
//! top row is the banner (sleep icon, title, `asleep since 2:02 PM · freed
//! 410 MB · Space Space to wake`), its bottom row the hint, its sides
//! [`SIDE`] columns. The snapshot keeps its BOTTOM-left corner where it was
//! (Claude Code's composer lives at the bottom) and is cropped at the top and
//! right when the pane is smaller than the capture.
//!
//! Keys ([`on_key`], pure): Space twice within [`DOUBLE_SPACE_MS`] or Enter
//! wake (exit 0). The first Space says "press Space again to wake"; any other
//! key flashes "asleep: Space Space wakes it" for [`FLASH_MS`]. Ctrl-C, q and
//! Esc do NOT exit: there is no "quit to the shell" (a bare shell in an agent
//! tab is a stuck tab). SIGUSR1 (agent-sleep.sh `wake`) wakes too; SIGTERM /
//! SIGHUP exit 1 quietly. Every exit restores the terminal.
//!
//! A wake is SAID (2026-12-17): the band reads "waking…" before the alternate
//! screen goes, the same words stay on the shell's screen until the agent
//! draws (or the typed line's own `clear`), and the window wears `@tab_busy
//! waking <epoch>` with the focus notice posted ([`mark_waking`]), so every
//! sidebar row says it too: Space Space runs no script that would.
//!
//! It blocks on poll(2) over stdin and a signal self-pipe with NO timeout
//! while nothing is shown for a while: the only timed wait is the one that
//! takes a flashed hint down again. A record or snapshot that cannot be read
//! still shows the frame ("snapshot unavailable") and still wakes: a bad file
//! must never strand the tab at a shell.

use crate::ansi::{self, StyledLine};
use crate::json::{self, Value};
use crate::menu::keys::{Key, KeyReader, ESC_WAIT};
use crate::palette;
use crate::sidebar::term::{self, Signals, SIGHUP, SIGTERM, SIGUSR1, SIGWINCH};
use crate::text;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: agent-ui sleep-view --record <path> [--once WxH [--plain]]";

/// Two Spaces within this many ms wake the agent.
pub const DOUBLE_SPACE_MS: u64 = 1000;
/// How long the "asleep: Space Space wakes it" flash stays up.
pub const FLASH_MS: u64 = 1500;
/// The sleep icon: Nerd Font `nf-md-sleep` (U+F04B2), the same glyph the
/// sidebar row wears for an asleep agent ([`crate::sidebar::layout`]).
pub const ICON: &str = "\u{f04b2}";
/// The most of a snapshot file read (a pane's screen is a few KB).
const SNAPSHOT_MAX: u64 = 4 << 20;

/// The band round a sleeping pane, and the ink of the words on it. Lavender:
/// no state wears it (blue works, yellow asks, red failed, mauve is parked,
/// violet paused).
pub const BAND: &str = "lavender";
const BAND_INK: &str = "crust";
/// The band's side columns: two cells are about as wide as one row is tall.
pub const SIDE: u16 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub record: Option<PathBuf>,
    pub once: Option<(u16, u16)>,
    pub plain: bool,
}

pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut a = Args { record: None, once: None, plain: false };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--record" => a.record = Some(PathBuf::from(val()?)),
            "--once" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or_else(|| format!("--once wants WxH, not {v:?}"))?;
                let n = |s: &str| s.parse::<u16>().map_err(|_| format!("bad size {v:?}"));
                a.once = Some((n(w)?, n(h)?));
            }
            "--plain" => a.plain = true,
            _ => return Err(format!("unknown argument {arg:?}")),
        }
    }
    Ok(a)
}

/// What the viewer shows from the sleep record (every field optional: a
/// missing one only drops its words from the banner).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Record {
    /// `@agent_summary` when it went to sleep.
    pub title: String,
    /// The harness kind (`claude`, `abby`, `codex`, ...): its AgentMarks
    /// logo follows the sleep icon in the banner ("" or unknown: none).
    pub kind: String,
    /// Epoch it went to sleep.
    pub slept_at: Option<i64>,
    /// The agent's RSS (process tree) before the kill: what sleeping freed.
    pub rss_kb: Option<u64>,
    /// The pane's size when the snapshot was taken.
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    /// The `capture-pane -e -p` dump.
    pub snapshot: Option<PathBuf>,
}

impl Record {
    /// The record at `path`; None when it cannot be read or parsed. A
    /// record without `snapshot` looks for `<same name>.ansi` beside it.
    pub fn load(path: &Path) -> Option<Record> {
        let text = std::fs::read_to_string(path).ok()?;
        let v = json::parse(&text).ok()?;
        let num = |k: &str| v.get(k).and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0);
        let size = |k: &str| num(k).map(|n| n.min(f64::from(u16::MAX)) as u16).filter(|n| *n > 0);
        let snapshot = v
            .get("snapshot")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(path.with_extension("ansi")));
        Some(Record {
            title: v.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string(),
            kind: v.get("kind").and_then(Value::as_str).unwrap_or("").trim().to_string(),
            slept_at: num("slept_at").map(|n| n as i64),
            rss_kb: num("rss_kb").map(|n| n as u64),
            cols: size("cols"),
            rows: size("rows"),
            snapshot,
        })
    }
}

/// The snapshot's lines, top to bottom, as captured: `rows` of them when the
/// record knows its height (tmux drops trailing empty lines; they come back
/// as blanks, so the bottom stays the bottom). None: no readable snapshot.
pub fn load_snapshot(rec: &Record) -> Option<Vec<StyledLine>> {
    use std::io::Read;
    let f = std::fs::File::open(rec.snapshot.as_ref()?).ok()?;
    let mut raw = Vec::new();
    f.take(SNAPSHOT_MAX).read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    Some(snapshot_lines(&text, rec.rows))
}

/// [`load_snapshot`]'s pure half.
pub fn snapshot_lines(text: &str, rows: Option<u16>) -> Vec<StyledLine> {
    let mut lines: Vec<StyledLine> = text.lines().map(ansi::parse_line).collect();
    if let Some(r) = rows.map(usize::from) {
        if lines.len() > r {
            lines.drain(..lines.len() - r);
        }
        while lines.len() < r {
            lines.push(StyledLine { spans: Vec::new() });
        }
    }
    lines
}

// ---------------------------------------------------------------- keys

/// The footer's hint line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    /// The standing hint.
    Idle,
    /// One Space so far: "press Space again to wake".
    Again,
    /// Some other key: "asleep: Space Space wakes it".
    Asleep,
    /// Woken: the last frame.
    Waking,
}

/// The key state: when the first Space came, and the hint up until when.
/// Times are milliseconds on any monotonic clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyState {
    pub space_at: Option<u64>,
    pub hint: Hint,
    pub hint_until: Option<u64>,
}

impl Default for KeyState {
    fn default() -> KeyState {
        KeyState { space_at: None, hint: Hint::Idle, hint_until: None }
    }
}

impl KeyState {
    /// The hint showing at `now` (a flash past its time is the standing one).
    pub fn hint_at(&self, now: u64) -> Hint {
        match self.hint_until {
            Some(t) if now < t => self.hint,
            _ => Hint::Idle,
        }
    }
}

/// One key at `now` → the next state, and whether it wakes the agent.
pub fn on_key(st: KeyState, key: Key, now: u64) -> (KeyState, bool) {
    match key {
        Key::Enter => (st, true),
        Key::Char(' ') => match st.space_at {
            Some(t) if now.saturating_sub(t) <= DOUBLE_SPACE_MS => (st, true),
            _ => (KeyState { space_at: Some(now), hint: Hint::Again, hint_until: Some(now + DOUBLE_SPACE_MS) }, false),
        },
        // Mouse reports are never asked for; one that comes anyway is no key.
        Key::Mouse(_) => (st, false),
        // Ctrl-C, q, Esc and everything else: a reminder, never an exit.
        _ => (KeyState { space_at: None, hint: Hint::Asleep, hint_until: Some(now + FLASH_MS) }, false),
    }
}

// ---------------------------------------------------------------- colour

/// A snapshot cell's style as captured, less its blink: nothing in a still
/// picture moves.
pub fn still(st: Style) -> Style {
    let blink = Modifier::SLOW_BLINK | Modifier::RAPID_BLINK;
    Style { add_modifier: st.add_modifier - blink, ..st }
}

// ---------------------------------------------------------------- frame

/// Everything one frame needs.
#[derive(Debug, Clone, Default)]
pub struct Sleep {
    pub rec: Record,
    /// None: no readable snapshot.
    pub lines: Option<Vec<StyledLine>>,
}

impl Sleep {
    /// The viewer for a record path: whatever of it can be read.
    pub fn load(path: Option<&Path>) -> Sleep {
        let rec = path.and_then(Record::load).unwrap_or_default();
        let lines = load_snapshot(&rec);
        Sleep { rec, lines }
    }
}

/// `freed 410 MB` from the record's RSS ("" without one).
pub fn freed_words(rss_kb: Option<u64>) -> String {
    match rss_kb {
        Some(kb) if kb > 0 => format!("freed {} MB", (kb + 512) / 1024),
        _ => String::new(),
    }
}

/// Write `s` at (x, y) in `st`, at most `max` columns → the x after it.
fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, max: u16, st: Style) -> u16 {
    if max == 0 {
        return x;
    }
    buf.set_stringn(x, y, s, usize::from(max), st).0
}

/// Fill row `y` in `st`.
fn fill_row(buf: &mut Buffer, y: u16, st: Style) {
    let a = buf.area;
    for x in a.x..a.x + a.width {
        buf[(x, y)].reset();
        buf[(x, y)].set_style(st);
    }
}

/// One frame into `buf` at wall-clock `now` (epoch seconds, for the "since"
/// words) with `hint` in the footer.
pub fn render(s: &Sleep, hint: Hint, now: f64, buf: &mut Buffer) {
    let area = buf.area;
    let (w, h) = (area.width, area.height);
    if w == 0 || h == 0 {
        return;
    }
    let canvas = Style::default().bg(palette::color("base")).fg(palette::color("text"));
    for y in area.y..area.y + h {
        fill_row(buf, y, canvas);
    }
    let bar = palette::color(BAND);
    let ink = Style::default().fg(palette::color(BAND_INK)).bg(bar);
    let key = ink.add_modifier(Modifier::BOLD);

    // The banner: icon and title on the left, the facts on the right.
    let top = area.y;
    fill_row(buf, top, Style::default().bg(bar));
    let since = s.rec.slept_at.map(|t| text::when(t, now)).filter(|w| !w.is_empty());
    let mut facts: Vec<Vec<(String, Style)>> = Vec::new();
    if let Some(t) = &since {
        facts.push(vec![(format!("asleep since {t}"), ink)]);
    }
    let freed = freed_words(s.rec.rss_kb);
    if !freed.is_empty() {
        facts.push(vec![(freed, ink)]);
    }
    if hint == Hint::Waking {
        facts = vec![vec![("waking…".into(), key)]];
    } else {
        facts.push(vec![("Space Space".into(), key), (" to wake".into(), ink)]);
    }
    let width = |v: &[(String, Style)]| v.iter().map(|(t, _)| text::dwidth(t)).sum::<usize>();
    let title = if s.rec.title.is_empty() { "asleep".to_string() } else { s.rec.title.clone() };
    // Drop facts from the left (since, then freed) until the title keeps at
    // least a few columns; the wake keys always stay.
    let left_min = 4 + text::dwidth(&title).min(16);
    loop {
        let right: usize = facts.iter().map(|f| width(f)).sum::<usize>() + 3 * facts.len().saturating_sub(1) + 1;
        if facts.len() == 1 || left_min + right <= usize::from(w) {
            break;
        }
        facts.remove(0);
    }
    let right_w: usize = facts.iter().map(|f| width(f)).sum::<usize>() + 3 * facts.len().saturating_sub(1) + 1;
    let x = put(buf, area.x, top, " ", w, Style::default().bg(bar));
    let x = put(buf, x, top, ICON, w.saturating_sub(x - area.x), key);
    // Which harness sleeps here: its one-cell AgentMarks logo (in the band's
    // ink: the brand hues are made for dark ground).
    let hn = crate::model::Harness::named(&s.rec.kind);
    let x = if hn == crate::model::Harness::OTHER { x } else {
        put(buf, x, top, &format!(" {}", hn.glyph()), w.saturating_sub(x - area.x), ink)
    };
    let x = put(buf, x, top, "  ", w.saturating_sub(x - area.x), Style::default().bg(bar));
    let room = usize::from(w.saturating_sub(x - area.x)).saturating_sub(right_w + 2);
    let t = text::clip(&title, room.max(1));
    put(buf, x, top, &t, room as u16, key);
    let mut rx = (area.x + w).saturating_sub(right_w as u16).max(area.x);
    for (i, f) in facts.iter().enumerate() {
        if i > 0 {
            rx = put(buf, rx, top, " · ", (area.x + w).saturating_sub(rx), ink);
        }
        for (t, st) in f {
            rx = put(buf, rx, top, t, (area.x + w).saturating_sub(rx), *st);
        }
    }

    if h < 2 {
        return;
    }
    // The footer: the standing hint, or the flash.
    let foot = area.y + h - 1;
    fill_row(buf, foot, Style::default().bg(bar));
    let line: Vec<(&str, Style)> = match hint {
        Hint::Idle => vec![(" ", ink), ("Space Space", key), (" or ", ink), ("Enter", key),
            (" wakes it and resumes this conversation", ink)],
        Hint::Again => vec![(" press ", ink), ("Space", key), (" again to wake", ink)],
        Hint::Asleep => vec![(" asleep: ", ink), ("Space Space", key),
            (" wakes it", ink)],
        Hint::Waking => vec![(" waking…", key), (" resuming this conversation", ink)],
    };
    let mut fx = area.x;
    for (t, st) in line {
        fx = put(buf, fx, foot, t, (area.x + w).saturating_sub(fx), st);
    }

    // The sides, between the two rows; none on a pane too narrow for them.
    let side = if w >= 6 * SIDE { SIDE } else { 0 };
    for y in top + 1..foot {
        for x in (area.x..area.x + side).chain(area.x + w - side..area.x + w) {
            buf[(x, y)].set_symbol(" ").set_style(Style::default().bg(bar));
        }
    }

    // The snapshot, bottom-left anchored inside the band.
    let inner = Rect::new(area.x + side, top + 1, w - 2 * side, foot - top - 1);
    if inner.height == 0 {
        return;
    }
    match &s.lines {
        Some(lines) if !lines.is_empty() => {
            let n = lines.len();
            let shown = n.min(usize::from(inner.height));
            let first_y = inner.y + inner.height - shown as u16;
            for (k, l) in lines[n - shown..].iter().enumerate() {
                let y = first_y + k as u16;
                let mut x = inner.x;
                for (st, t) in &l.spans {
                    if x >= inner.x + inner.width {
                        break;
                    }
                    x = put(buf, x, y, t, inner.x + inner.width - x, still(*st));
                }
                // Painted backgrounds (a composer box's fill) run to the
                // capture's width only: past the line, the plain base.
            }
        }
        _ => {
            let msg = "snapshot unavailable";
            let mw = text::dwidth(msg) as u16;
            let x = inner.x + inner.width.saturating_sub(mw) / 2;
            let y = inner.y + inner.height / 2;
            put(buf, x, y, msg, inner.width, Style::default().fg(palette::color("overlay2")));
        }
    }
}

// ---------------------------------------------------------------- run

pub fn run(args: &[String]) -> ExitCode {
    // FIRST, before anything reads the record (up to SNAPSHOT_MAX): the
    // wake's SIGUSR1 may come the moment this process exists, and its
    // default action kills it (exit 158, the tab stranded at a shell). One
    // caught this early is still in the pipe, so the loop's first wait
    // wakes. Ctrl-C, Ctrl-\ and Ctrl-Z before raw mode kill or stop nothing.
    let sig = Signals::install_with(&[SIGHUP, SIGTERM, SIGWINCH, SIGUSR1]);
    term::ignore(&[term::SIGINT, term::SIGQUIT, term::SIGTSTP]);
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            // A bad command line still must not strand the tab: show the
            // frame anyway when interactive (no record), and say why.
            eprintln!("agent-ui sleep-view: {e}\n{USAGE}");
            if args.iter().any(|x| x == "--once") {
                return ExitCode::from(2);
            }
            Args { record: None, once: None, plain: false }
        }
    };
    let s = Sleep::load(a.record.as_deref());
    if let Some((w, h)) = a.once {
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        render(&s, Hint::Idle, text::now(), &mut buf);
        let mut out = io::stdout().lock();
        for l in crate::menu::render::dump(&buf, !a.plain) {
            let _ = writeln!(out, "{l}");
        }
        return ExitCode::SUCCESS;
    }
    let r = match sig {
        Ok(sig) => interactive(&s, &sig),
        Err(e) => Err(Fail::Io(e)),
    };
    if let Err(Fail::NoTerm(e) | Fail::Io(e)) = &r {
        eprintln!("agent-ui sleep-view: {e}");
    }
    ExitCode::from(exit_code(&r))
}

/// Why the viewer stopped short of a wake or a leave.
#[derive(Debug)]
pub enum Fail {
    /// The terminal would not go raw at all (no tty): nothing can be shown
    /// or pressed, so waking is the only way out of the tab.
    NoTerm(io::Error),
    /// Anything once the terminal was up (a draw, a read, the wait): never a
    /// wake, which would resume the agent with nobody asking.
    Io(io::Error),
}

/// The exit code: 0 wakes the agent (agent-sleep.sh resumes it), else not.
/// A wake (true) or no terminal at all: 0; a leave (SIGTERM / SIGHUP, the
/// terminal gone) or an error once it was up: 1.
pub fn exit_code(r: &Result<bool, Fail>) -> u8 {
    match r {
        Ok(true) | Err(Fail::NoTerm(_)) => 0,
        Ok(false) | Err(Fail::Io(_)) => 1,
    }
}

/// Raw mode, the alternate screen, the cursor hidden; undone on drop (every
/// exit: wake, signal, error). No mouse reporting: a click is tmux's.
struct TermGuard;

/// The modes a killed program (the SIGTERMed harness) may have left on,
/// off: mouse reporting (X10/normal, button, any-motion, SGR), focus
/// reports, bracketed paste, the kitty keyboard flags, modifyOtherKeys. A
/// click report left on would read as keys (X10's `ESC [ M` + a 0x20
/// button byte is a Space).
const RESET_MODES: &[u8] = b"\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1004l\x1b[?2004l\x1b[<u\x1b[>4;0m";

impl TermGuard {
    fn new() -> io::Result<TermGuard> {
        crossterm::terminal::enable_raw_mode()?;
        let g = TermGuard;
        // (From here the guard undoes raw mode, whatever fails.)
        let mut o = io::stdout().lock();
        o.write_all(RESET_MODES)?;
        o.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J")?;
        o.flush()?;
        // Type-ahead from the shell's hand-off to this viewer is not a wake.
        term::flush_input(0);
        Ok(g)
    }
}

/// Strips X10 mouse reports (`ESC [ M` and three payload bytes, any value)
/// from raw input before the key parser sees them, across reads: a report
/// cut off by a read is held for the rest. (Only a terminal left in that
/// mode sends them: [`RESET_MODES`] turns it off, this covers the reports
/// already on their way.)
#[derive(Debug, Default)]
pub struct X10 {
    held: Vec<u8>,
}

impl X10 {
    pub fn strip(&mut self, data: &[u8]) -> Vec<u8> {
        let mut b = std::mem::take(&mut self.held);
        b.extend_from_slice(data);
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            let tail = &b[i..];
            if tail.starts_with(b"\x1b[M") {
                if tail.len() >= 6 {
                    i += 6;
                    continue;
                }
                self.held = tail.to_vec();
                break;
            }
            // (A read that ends in `ESC` or `ESC [`: maybe a report's start.)
            if tail.len() < 3 && b"\x1b[M".starts_with(tail) {
                self.held = tail.to_vec();
                break;
            }
            out.push(b[i]);
            i += 1;
        }
        out
    }

    /// Bytes held for a report's rest.
    pub fn pending(&self) -> bool {
        !self.held.is_empty()
    }

    /// Nothing followed: a bare `ESC` / `ESC [` goes on to the key parser;
    /// a cut report's head is dropped.
    pub fn flush(&mut self) -> Vec<u8> {
        let h = std::mem::take(&mut self.held);
        if h.starts_with(b"\x1b[M") {
            Vec::new()
        } else {
            h
        }
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let mut o = io::stdout().lock();
        let _ = o.write_all(b"\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = o.flush();
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

type Term = ratatui::Terminal<ratatui::backend::CrosstermBackend<BufWriter<io::Stdout>>>;

/// Block on keys and signals until a wake (true) or a SIGTERM / SIGHUP /
/// a vanished terminal (false). (`sig`: installed first thing, [`run`].)
fn interactive(s: &Sleep, sig: &Signals) -> Result<bool, Fail> {
    let guard = TermGuard::new().map_err(Fail::NoTerm)?;
    let woken = up(s, sig).map_err(Fail::Io)?;
    if woken {
        mark_waking();
        drop(guard);
        // (Best effort: the wake goes on whatever the terminal says.)
        let mut o = io::stdout().lock();
        let _ = o.write_all(waking_words(&s.rec).as_bytes());
        let _ = o.flush();
    }
    Ok(woken)
}

/// The shell's screen between this viewer and the agent's first frame: wiped
/// (the typed line is on it), "waking <title>…" at the top.
pub fn waking_words(rec: &Record) -> String {
    let (r, g, b) = palette::rgb(BAND);
    let what = text::clip(&text::sanitize(&rec.title), 60);
    let what = if what.is_empty() { String::new() } else { format!(" {}", what.trim_end_matches('…')) };
    format!("\x1b[H\x1b[2J\x1b[38;2;{r};{g};{b}m{ICON}  waking{what}…\x1b[0m\r\n")
}

/// `@tab_busy waking <now>` on this pane's window, then the focus notice
/// (tab-busy-lib.sh's contract, [`mark_args`]; nobody clears it: it counts
/// only while the tab is marked asleep). Outside tmux, or no answer within a moment:
/// nothing, a wake never waits on its row.
fn mark_waking() {
    let Some(pane) = std::env::var("TMUX_PANE").ok().filter(|p| p.starts_with('%')) else { return };
    let mut c = crate::tmux::Tmux::from_env().command();
    c.args(mark_args(&pane, text::now() as i64));
    let set = crate::proc::run(c, None, MARK_WAIT).is_ok_and(|o| o.stdout.trim() == "1");
    // (Set but empty: post nothing, as the library.)
    if set && std::env::var("AGENT_FOCUS_NOTICE").map_or(true, |n| !n.is_empty()) {
        crate::sidebar::notice::post(&crate::sidebar::notice::names()[1]);
    }
}

/// The tmux command that writes the mark, printing 1 when it did: the
/// library's own test and write in one call. The newest mark wins, but a live
/// `waking` stays its first writer's (agent-sleep.sh's, which takes away only
/// the exact value it wrote).
pub fn mark_args(pane: &str, now: i64) -> Vec<String> {
    let since = now - crate::view::BUSY_TTL;
    let theirs = "#{&&:#{m:waking *,#{@tab_busy}},#{!=:#{@agent_asleep},}}";
    let fresh = format!("#{{e|>:#{{s/^[a-z]* //:@tab_busy}},{since}}}");
    ["if-shell", "-F", "-t", pane, &format!("#{{!:#{{&&:{theirs},{fresh}}}}}"),
        &format!("set-option -w -t {pane} @tab_busy 'waking {now}' ; display-message -p 1")].map(String::from).to_vec()
}

/// The longest a wake waits for tmux to take its mark.
const MARK_WAIT: Duration = Duration::from_millis(300);

/// [`interactive`] once the terminal is up: every error here is [`Fail::Io`].
fn up(s: &Sleep, sig: &Signals) -> io::Result<bool> {
    let mut term: Term =
        ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(BufWriter::with_capacity(1 << 16, io::stdout())))?;
    let t0 = Instant::now();
    let ms = || t0.elapsed().as_millis() as u64;
    let mut reader = KeyReader::new();
    let mut x10 = X10::default();
    let mut st = KeyState::default();
    let mut shown: Option<(Hint, (u16, u16))> = None;
    loop {
        let now = ms();
        let hint = st.hint_at(now);
        let size = crossterm::terminal::size()?;
        if shown != Some((hint, size)) {
            term.autoresize()?;
            term.draw(|f| render(s, hint, text::now(), f.buffer_mut()))?;
            shown = Some((hint, size));
        }
        // No timeout at all unless a hint is up: then only until it goes.
        let wait = match st.hint_until {
            Some(t) if t > now => Duration::from_millis(t - now),
            _ => Duration::MAX,
        };
        let (ready, []) = sig.wait(0, [], wait)?;
        let f = sig.take();
        if f.wake {
            waking(&mut term, s);
            return Ok(true);
        }
        if f.exit {
            return Ok(false);
        }
        if f.resize {
            term.clear()?;
            shown = None;
        }
        if !ready {
            continue;
        }
        let Some(bytes) = term::read_stdin()? else { return Ok(false) };
        let mut keys = reader.feed(&x10.strip(&bytes));
        // A read that ended inside a sequence (or on a bare ESC, or inside
        // an X10 report) waits ESC_WAIT for the rest.
        while reader.pending() || x10.pending() {
            let (more, []) = sig.wait(0, [], ESC_WAIT)?;
            match more.then(term::read_stdin).transpose()? {
                Some(Some(b)) => keys.extend(reader.feed(&x10.strip(&b))),
                _ => {
                    let rest = x10.flush();
                    keys.extend(reader.feed(&rest));
                    keys.extend(reader.flush());
                }
            }
        }
        for k in keys {
            let (next, wake) = on_key(st, k, ms());
            if wake {
                waking(&mut term, s);
                return Ok(true);
            }
            st = next;
        }
    }
}

/// The last frame: "waking…" in the band (a draw that fails changes nothing:
/// it wakes).
fn waking(term: &mut Term, s: &Sleep) {
    let _ = term.draw(|f| render(s, Hint::Waking, text::now(), f.buffer_mut()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn args() {
        let a = parse_args(&s(&["--record", "/x/s.json", "--once", "100x30", "--plain"])).unwrap();
        assert_eq!(a, Args { record: Some("/x/s.json".into()), once: Some((100, 30)), plain: true });
        assert!(parse_args(&s(&["--once", "100"])).is_err());
        assert!(parse_args(&s(&["--bogus"])).is_err());
    }

    /// Space Space within a second wakes; a slow second Space starts over;
    /// Enter wakes; any other key (Ctrl-C, q, Esc) only flashes the hint
    /// and breaks a half-typed double Space.
    #[test]
    fn keys_state_machine() {
        let k0 = KeyState::default();
        let (k1, wake) = on_key(k0, Key::Char(' '), 10_000);
        assert!(!wake);
        assert_eq!((k1.hint_at(10_000), k1.hint_at(10_999), k1.hint_at(11_000)), (Hint::Again, Hint::Again, Hint::Idle));
        assert!(on_key(k1, Key::Char(' '), 10_900).1);
        // Too slow: the second Space is a new first.
        let (k2, wake) = on_key(k1, Key::Char(' '), 11_200);
        assert!(!wake && k2.space_at == Some(11_200));
        assert!(on_key(k2, Key::Char(' '), 11_700).1);
        assert!(on_key(k0, Key::Enter, 5).1);
        for k in [Key::CtrlC, Key::Char('q'), Key::Esc, Key::Char('x'), Key::Up] {
            let (n, wake) = on_key(k1, k, 10_100);
            assert!(!wake, "{k:?}");
            assert_eq!((n.space_at, n.hint_at(10_100), n.hint_at(11_599), n.hint_at(11_600)),
                (None, Hint::Asleep, Hint::Asleep, Hint::Idle), "{k:?}");
            // The broken pair: a Space after it is a first Space again.
            assert!(!on_key(n, Key::Char(' '), 10_200).1);
        }
    }

    fn fixture(dir: &Path, snap: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let ansi = dir.join("abc.ansi");
        std::fs::write(&ansi, snap).unwrap();
        let rec = dir.join("abc.json");
        let now = text::now() as i64;
        std::fs::write(&rec, format!(
            "{{\"sid\":\"abc\",\"kind\":\"claude\",\"title\":\"Fix the pin expiry\",\"slept_at\":{},\"rss_kb\":419840,\
             \"cols\":100,\"rows\":30,\"snapshot\":\"{}\"}}", now - 60, ansi.display())).unwrap();
        rec
    }

    fn plain(buf: &Buffer) -> Vec<String> {
        crate::menu::render::dump(buf, false)
    }

    /// `--once 100x30` on a fixture: the banner says what and since when,
    /// the snapshot is there in its own colours, its bottom line right above
    /// the band's bottom row, and the band goes all the way round.
    #[test]
    fn renders_the_band_and_the_snapshot_in_colour() {
        let dir = std::env::temp_dir().join(format!("agent-ui-sleep-{}", std::process::id()));
        let mut snap: Vec<String> = (0..27).map(|i| format!("line {i}")).collect();
        snap.push("\x1b[38;2;250;179;135mwarm text\x1b[0m".into());
        snap.push("╭──────╮".into());
        snap.push("│ > hi │".into());
        let rec = fixture(&dir, &snap.join("\n"));
        let s = Sleep::load(Some(&rec));
        assert_eq!(s.rec.rows, Some(30));
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 30));
        render(&s, Hint::Idle, text::now(), &mut buf);
        let p = plain(&buf);
        assert!(p[0].contains(ICON) && p[0].contains("Fix the pin expiry"), "{}", p[0]);
        assert!(p[0].contains("asleep since ") && p[0].contains("freed 410 MB") && p[0].contains("Space Space to wake"), "{}", p[0]);
        assert!(p[29].contains("Space Space or Enter wakes it"), "{}", p[29]);
        // 30 captured rows between the band's two: the bottom 28 shown.
        assert!(p[28].starts_with("  │ > hi │"), "{}", p[28]);
        assert!(p[1].trim_end() == "  line 2", "{}", p[1]);
        assert!(!p.iter().any(|l| l.contains("line 1 ")));
        // The band: every cell of the top and bottom rows and of the sides.
        let band = palette::color(BAND);
        for y in 0..30 {
            for x in 0..100 {
                let edge = y == 0 || y == 29 || x < SIDE || x >= 100 - SIDE;
                assert_eq!(buf[(x, y)].bg == band, edge, "({x},{y})");
            }
        }
        // Nothing faded: the warm line is as captured, plain text the live ink.
        let row = p.iter().position(|l| l.contains("warm text")).unwrap() as u16;
        assert_eq!(buf[(SIDE, row)].fg, Color::Rgb(250, 179, 135));
        assert_eq!(buf[(SIDE, 1)].fg, palette::color("text"));
        // A flash replaces the standing hint.
        render(&s, Hint::Asleep, text::now(), &mut buf);
        assert!(plain(&buf)[29].contains("asleep: Space Space wakes it"));
        render(&s, Hint::Again, text::now(), &mut buf);
        assert!(plain(&buf)[29].contains("press Space again to wake"));
        // Woken: the last frame says so, top and bottom.
        render(&s, Hint::Waking, text::now(), &mut buf);
        let p = plain(&buf);
        assert!(p[0].contains("waking…") && !p[0].contains("to wake") && p[29].contains("waking…"), "{} / {}", p[0], p[29]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No record, or a record whose snapshot is gone: still the frame,
    /// the wake keys, and "snapshot unavailable".
    #[test]
    fn missing_files_still_show_the_frame() {
        for s in [Sleep::load(None), Sleep::load(Some(Path::new("/nonexistent/x.json")))] {
            let mut buf = Buffer::empty(Rect::new(0, 0, 60, 12));
            render(&s, Hint::Idle, text::now(), &mut buf);
            let p = plain(&buf);
            assert!(p[0].contains("asleep") && p[0].contains("Space Space to wake"), "{}", p[0]);
            assert!(p.iter().any(|l| l.contains("snapshot unavailable")));
        }
        // Narrow: the facts go, the wake keys stay.
        let s = Sleep { rec: Record { title: "t".into(), slept_at: Some(1), rss_kb: Some(2048), ..Record::default() }, lines: None };
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 6));
        render(&s, Hint::Idle, text::now(), &mut buf);
        assert!(plain(&buf)[0].contains("Space Space to wake"), "{}", plain(&buf)[0]);
    }

    #[test]
    fn snapshot_rows_keep_the_bottom() {
        // tmux dropped two trailing blank lines: they come back at the bottom.
        let l = snapshot_lines("a\nb\nc", Some(5));
        assert_eq!(l.iter().map(StyledLine::plain).collect::<Vec<_>>(), ["a", "b", "c", "", ""]);
        let l = snapshot_lines("a\nb\nc", Some(2));
        assert_eq!(l.iter().map(StyledLine::plain).collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!(freed_words(Some(419_840)), "freed 410 MB");
        assert_eq!(freed_words(None), "");
    }

    #[test]
    fn still_keeps_everything_but_the_blink() {
        let st = Style::default().fg(Color::Indexed(2)).bg(Color::Red)
            .add_modifier(Modifier::REVERSED | Modifier::DIM | Modifier::SLOW_BLINK | Modifier::RAPID_BLINK);
        let k = still(st);
        assert_eq!((k.fg, k.bg, k.add_modifier), (st.fg, st.bg, Modifier::REVERSED | Modifier::DIM));
    }

    /// Keys from raw bytes as the loop reads them: X10 stripped, then the
    /// parser; each read, then the ESC_WAIT flush.
    fn keys_of(reads: &[&[u8]]) -> Vec<Key> {
        let (mut x, mut r, mut keys) = (X10::default(), KeyReader::new(), Vec::new());
        for b in reads {
            keys.extend(r.feed(&x.strip(b)));
        }
        let rest = x.flush();
        keys.extend(r.feed(&rest));
        keys.extend(r.flush());
        keys
    }

    #[test]
    fn x10_mouse_reports_are_never_spaces() {
        // A left press and release at (1,1): button bytes 0x20 (a Space) and
        // 0x23, the coordinates 0x21. Two clicks: no key at all.
        let click: &[u8] = b"\x1b[M\x20\x21\x21\x1b[M\x23\x21\x21";
        assert_eq!(keys_of(&[click, click]), vec![]);
        // Past column 95 the payload is not UTF-8.
        assert_eq!(keys_of(&[b"\x1b[M\x20\xff\xc0"]), vec![]);
        // Cut by a read anywhere, still nothing; typing around it stays.
        for cut in 1..6 {
            let (a, b) = click.split_at(cut);
            assert_eq!(keys_of(&[a, b]), vec![], "cut at {cut}");
        }
        assert_eq!(keys_of(&[b"a\x1b[M\x20!!", b" "]), vec![Key::Char('a'), Key::Char(' ')]);
        // A bare ESC (or ESC [) at a read's end is still an Esc, an arrow
        // still an arrow; a cut report's head with nothing after: dropped.
        assert_eq!(keys_of(&[b"\x1b"]), vec![Key::Esc]);
        assert_eq!(keys_of(&[b"\x1b[", b"A"]), keys_of(&[b"\x1b[A"]));
        assert_eq!(keys_of(&[b"\x1b[M\x20"]), vec![]);
        // And no wake from them: two clicks, as on_key sees them.
        let mut st = KeyState::default();
        for k in keys_of(&[click, click]) {
            let (n, wake) = on_key(st, k, 10);
            assert!(!wake);
            st = n;
        }
    }

    #[test]
    fn only_a_wake_or_no_terminal_exits_zero() {
        let e = || io::Error::from(io::ErrorKind::Other);
        assert_eq!(exit_code(&Ok(true)), 0);
        assert_eq!(exit_code(&Ok(false)), 1);
        assert_eq!(exit_code(&Err(Fail::NoTerm(e()))), 0);
        // An EIO / EBADF once the terminal was up: never a wake.
        assert_eq!(exit_code(&Err(Fail::Io(e()))), 1);
    }

    /// What stays on the shell's screen, and the mark's one tmux call.
    #[test]
    fn a_wake_is_said() {
        let w = waking_words(&Record { title: "Fix\x1b[31m it".into(), ..Record::default() });
        assert!(w.starts_with("\x1b[H\x1b[2J") && w.contains("waking Fix") && w.contains("it…") && !w.contains("\x1b[31m"), "{w:?}");
        assert!(waking_words(&Record::default()).contains("waking…"));
        let a = mark_args("%7", 1000);
        assert_eq!(&a[..4], ["if-shell", "-F", "-t", "%7"]);
        assert!(a[4].contains("@agent_asleep") && a[4].contains(",955}"), "{}", a[4]);
        assert_eq!(a[5], "set-option -w -t %7 @tab_busy 'waking 1000' ; display-message -p 1");
    }
}
