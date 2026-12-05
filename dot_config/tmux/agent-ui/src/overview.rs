//! `agent-ui overview`: one full-screen view of everything running, in
//! place of both the sidebar and the window he is on (⌥W ⇥).
//!
//! The screen ([`render`]): a header line; on the left, 40 columns of the
//! sidebar itself (its own layout code over the same view, whichever
//! `@sidebar_view` says: by space or the inbox, DESK and all); on the right,
//! every space as a REGION of cards ([`model`]): a card per task agent
//! (state, letter, title, % done and its bar, age, the activity line, its
//! kids), the idle ones folded, the pins, the shells, the home; DESK and
//! PARKED as regions of their own. Smaller than 100 x 30: the left column
//! alone, full size.
//!
//! Opening: a full-screen popup, `display-popup -E -B -w 100% -h 100%`
//! running this. Inside ([`nav`]): arrows move, a letter selects its agent
//! (goes straight there when it is not drawn), ⏎ or a click closes the
//! overview and goes there, esc / ⌥W ⇥ close it.
//!
//! Live like the sidebar: the agent-state and focus Darwin notices wake a
//! debounced re-read, a 5 s safety net besides, the spinner's clock only
//! while a spinner is on screen, the insight worker's result when it lands
//! (the first frame never waits for it: [`feed`]); nothing runs while it is
//! closed (it is a popup process). Read-only: no `@agent_key` writes.
//!
//! LATER PARTS (none drawn yet, no placeholders): LEFTOVERS, MACHINE, ptys
//! and processes, message and route edges, the ◆ subagent rows, the `/`
//! route line. Each is a [`model::Region`] field or region of its own.
//!
//! ```text
//! agent-ui overview --client <tty>
//! agent-ui overview --once <W>x<H> [--client <tty>] [--plain]
//! ```

pub mod feed;
pub mod model;
pub mod nav;
pub mod render;

use crate::actions::Actions;
use crate::menu::keys::{KeyReader, ESC_WAIT};
use crate::sidebar::layout::Target;
use crate::sidebar::notice::{self, Notices};
use crate::sidebar::term;
use crate::sidebar::{FALLBACK, SPIN_EVERY, TICK};
use crate::text;
use crate::tmux::{Snapshot, Tmux};
use crate::view::ViewModel;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: agent-ui overview --client <tty>
       agent-ui overview --once <W>x<H> [--client <tty>] [--plain]";

#[derive(Debug, Default, PartialEq)]
struct Args {
    client: Option<String>,
    once: Option<(u16, u16)>,
    plain: bool,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--client" => a.client = Some(it.next().ok_or("--client needs a tty")?.clone()),
            "--once" => {
                let s = it.next().ok_or("--once needs <W>x<H>")?;
                let (w, h) = s.split_once('x').ok_or_else(|| format!("bad size {s:?}"))?;
                a.once = Some((w.parse().map_err(|_| format!("bad size {s:?}"))?, h.parse().map_err(|_| format!("bad size {s:?}"))?));
            }
            "--plain" => a.plain = true,
            _ => return Err(format!("unknown argument {arg:?}")),
        }
    }
    Ok(a)
}

pub fn run(tmux: Tmux, args: &[String]) -> ExitCode {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("agent-ui overview: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if let Some((w, h)) = a.once {
        return once(tmux, &a, w, h);
    }
    let Some(client) = a.client else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match interactive(tmux, client) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("agent-ui overview: {e}");
            ExitCode::from(1)
        }
    }
}

/// The frame's options: the left column's (`left`) at spinner frame `spin`
/// and clock `now` (as the sidebar's `App::paint` passes them), the header's
/// clock and message.
fn opts(left: &crate::sidebar::layout::Opts, spin: usize, now: f64, msg: Option<String>) -> render::Opts {
    render::Opts {
        left: crate::sidebar::layout::Opts { spin, now: Some(now), ..left.clone() },
        clock: text::clock_hm(now as i64),
        msg,
        ..render::Opts::default()
    }
}

/// `--once`: one frame of the live server, read-only (the insight read in
/// place, as `sidebar --once` does: a one-shot may wait for it).
fn once(tmux: Tmux, a: &Args, w: u16, h: u16) -> ExitCode {
    let mut feed = feed::Feed::bare(tmux, a.client.clone(), crate::insight::Insights::off());
    feed.core.git.branch_wait = Duration::from_millis(500);
    feed.core.snapshot = feed.core.tmux.snapshot();
    let (mut view, left) = feed.build();
    crate::sidebar::activity::Activity::home().apply(&mut view);
    if !crate::insight::disabled() {
        crate::insight::fill(&mut view, &crate::insight::Engine::home().update(&feed.core.snapshot, text::now()));
    }
    let f = render::layout(&view, w, h, &opts(&left, 0, text::now(), None));
    let mut nav = nav::Nav::default();
    nav.settle(&f, view.cur_win.as_deref());
    let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
    render::paint(&f, nav.sel.as_deref(), &mut buf);
    let mut out = io::stdout().lock();
    if a.plain {
        for l in render::plain(&buf) {
            let _ = writeln!(out, "{}", l.trim_end());
        }
    } else {
        let _ = out.write_all(crate::sidebar::layout::to_ansi(&buf).as_bytes());
    }
    ExitCode::SUCCESS
}

/// The real effects: the core's [`Actions`] against the latest snapshot
/// (the same calls a sidebar click makes, `App::click`). A pending space's
/// claude opens in a popup of its own, which tmux refuses while this one is
/// up: `space.sh pending-popup` waits for this process to exit first.
struct Live {
    actions: Actions,
    client: String,
    snap: Snapshot,
}

impl nav::Effects for Live {
    fn go(&mut self, t: &Target) -> Result<(), String> {
        let me = std::process::id();
        match t {
            Target::Go { win, session } if self.snap.row_in(win, session).is_some_and(|w| w.is_pending()) => {
                self.actions.open_pending_after(&self.snap, &self.client, win, me)
            }
            Target::Go { win, session } | Target::Shell { win, session } | Target::Held { win, session } => {
                self.actions.go(&self.snap, &self.client, win, session)
            }
            Target::Session(s) => self.actions.goto_session(&self.snap, &self.client, s),
            Target::Pending(win) => self.actions.open_pending_after(&self.snap, &self.client, win, me),
            _ => Err("nothing to go to".into()),
        }
    }
}

/// Raw mode, the alternate screen, SGR mouse, no cursor; undone on drop.
struct TermGuard;

impl TermGuard {
    fn enter() -> io::Result<TermGuard> {
        crossterm::terminal::enable_raw_mode()?;
        let g = TermGuard;
        let mut o = io::stdout().lock();
        o.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[?1000h\x1b[?1006h")?;
        o.flush()?;
        Ok(g)
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let mut o = io::stdout().lock();
        let _ = o.write_all(b"\x1b[?1006l\x1b[?1000l\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = o.flush();
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

type Term = ratatui::Terminal<ratatui::backend::CrosstermBackend<BufWriter<io::Stdout>>>;

/// The screen: the view, the selection, the spinner, the frame laid out
/// next, and the frames that reached the screen ([`nav::Shown`]: input
/// resolves against those, never against `frame` before it is painted).
struct Screen {
    view: ViewModel,
    left: crate::sidebar::layout::Opts,
    here: Option<String>,
    nav: nav::Nav,
    spin: usize,
    frame: render::Frame,
    shown: nav::Shown,
    last: Option<Buffer>,
}

impl Screen {
    fn new(view: ViewModel, left: crate::sidebar::layout::Opts) -> Screen {
        let here = view.cur_win.clone();
        Screen { view, left, here, nav: nav::Nav::default(), spin: 0, frame: render::Frame::default(), shown: nav::Shown::default(), last: None }
    }

    /// Lay out the next frame at `w` x `h`.
    fn lay_at(&mut self, w: u16, h: u16) {
        self.frame = render::layout(&self.view, w, h, &opts(&self.left, self.spin, text::now(), self.nav.msg.clone()));
        self.nav.settle(&self.frame, self.here.as_deref());
    }

    fn lay(&mut self) -> io::Result<()> {
        let (w, h) = crossterm::terminal::size()?;
        self.lay_at(w, h);
        Ok(())
    }

    /// The frame laid out, painted (the selection lifted).
    fn buffer(&self) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, self.frame.width, self.frame.height));
        render::paint(&self.frame, self.nav.sel.as_deref(), &mut buf);
        buf
    }

    /// Write the frame when it changed; either way it is what is on screen
    /// from now on ([`nav::Shown::show`]).
    fn draw(&mut self, term: &mut Term) -> io::Result<()> {
        let buf = self.buffer();
        if self.last.as_ref() != Some(&buf) {
            term.draw(|f| {
                let b = f.buffer_mut();
                if b.area == buf.area {
                    b.content.clone_from(&buf.content);
                } else {
                    render::paint(&self.frame, self.nav.sel.as_deref(), b);
                }
            })?;
            self.last = Some(buf);
        }
        self.shown.show(self.frame.clone(), Instant::now());
        Ok(())
    }
}

/// Open to first frame: one snapshot, the view without insight, the frame
/// (`AGENT_UI_OVERVIEW_TRACE=<file>` appends the time it took).
fn interactive(tmux: Tmux, client: String) -> io::Result<()> {
    let t0 = Instant::now();
    let mut feed = feed::Feed::new(tmux.clone(), Some(client.clone()));
    let (view, left) = match feed.load() {
        Some(v) => v,
        None => feed.build(),
    };
    feed.core.git.branch_wait = crate::git::BRANCH_WAIT;
    let mut live = Live { actions: Actions::new(tmux), client, snap: feed.core.snapshot.clone() };
    let mut s = Screen::new(view, left);

    let sig = term::Signals::install()?;
    let notices = Notices::register(&notice::names());
    let _guard = TermGuard::enter()?;
    let mut term: Term = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(BufWriter::with_capacity(1 << 16, io::stdout())))?;
    s.lay()?;
    s.draw(&mut term)?;
    if let Ok(p) = std::env::var("AGENT_UI_OVERVIEW_TRACE") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "first_frame_us {}", t0.elapsed().as_micros());
        }
    }

    let mut reader = KeyReader::new();
    let mut next = Instant::now() + FALLBACK;
    let mut due: Option<Instant> = None;
    let mut spin_at = Instant::now() + SPIN_EVERY;
    let mut generation = feed.insight_generation();
    loop {
        let now = Instant::now();
        let mut wake = next.min(due.unwrap_or(next));
        if s.frame.spin {
            wake = wake.min(spin_at);
        }
        // Only while the insight worker holds a snapshot: its result.
        if feed.insights.pending() {
            wake = wake.min(now + TICK);
        }
        let (has_input, [noticed]) = sig.wait(0, [notices.fd()], wake.saturating_duration_since(now))?;
        let fired = sig.take();
        if fired.exit {
            return Ok(());
        }
        let mut relay = fired.resize;
        if noticed && notices.drain() > 0 {
            due.get_or_insert(Instant::now() + notice::DEBOUNCE);
        }
        if has_input {
            let Some(data) = term::read_stdin()? else { return Ok(()) };
            // A read that ended mid-sequence (or on a bare ESC) waits
            // ESC_WAIT for the rest; only silence makes a lone ESC "esc".
            let mut keys = reader.feed(&crate::review::arrows(&data));
            for _ in 0..8 {
                if !reader.pending() || !term::readable(0, ESC_WAIT)? {
                    break;
                }
                match term::read_stdin()? {
                    Some(more) => keys.extend(reader.feed(&crate::review::arrows(&more))),
                    None => return Ok(()),
                }
            }
            keys.extend(reader.flush());
            live.snap = feed.core.snapshot.clone();
            // Against the frame ON SCREEN (s.shown), not s.frame.
            if s.nav.handle(&keys, &s.shown, Instant::now(), &mut live) {
                return Ok(());
            }
            relay = true;
        }
        let now = Instant::now();
        if now >= next || due.is_some_and(|d| now >= d) {
            if let Some((view, left)) = feed.load() {
                s.view = view;
                s.left = left;
            }
            due = None;
            next = Instant::now() + FALLBACK;
            relay = true;
        }
        // An insight result landed: the same view, its insights filled in.
        let g = feed.insight_generation();
        if g != generation {
            generation = g;
            feed.insights.apply(&mut s.view);
            relay = true;
        }
        if s.frame.spin && now >= spin_at {
            s.spin = s.spin.wrapping_add(1);
            spin_at = now + SPIN_EVERY;
            relay = true;
        }
        if relay {
            s.lay()?;
        }
        // Input that arrived meanwhile was aimed at the frame on screen (the
        // one before this layout): handle it first, against that frame.
        if term::readable(0, Duration::ZERO)? {
            continue;
        }
        s.draw(&mut term)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn args() {
        let a = parse_args(&s(&["--client", "/dev/ttys004"])).unwrap();
        assert_eq!((a.client.as_deref(), a.once, a.plain), (Some("/dev/ttys004"), None, false));
        let a = parse_args(&s(&["--once", "200x55", "--plain"])).unwrap();
        assert_eq!((a.once, a.plain), (Some((200, 55)), true));
        assert!(parse_args(&s(&["--once", "200"])).is_err());
        assert!(parse_args(&s(&["--nope"])).is_err());
    }
}
