//! `agent-ui overview`: one full-screen view of everything running, in
//! place of the window he is on (⌥W ⇥); his sidebar stays beside it.
//!
//! A full screen shows what a list cannot: what each agent was asked and
//! what it is saying, big enough to triage without going there. So the
//! screen is a WALL of tiles, one per live agent ([`model`]: asking,
//! failed, done unseen, working, and idle ones active within the sidebar's
//! fold threshold), each its prompt, its reply bottom-aligned, its steps
//! while it works, its ask pinned at the bottom, its kids, its hour's state
//! timeline ([`tile`], [`timeline`]); a SHELF of chips at the bottom for
//! the rest ([`shelf`]); the header on top ([`render`]). Space PEEKS: the
//! selected agent's live pane over the whole wall ([`capture`]).
//!
//! Opening: a full-screen popup, `display-popup -E -B -w 100% -h 100%`
//! running this. Inside ([`nav`]): arrows move, a letter selects its agent
//! (goes straight there when it is not drawn), ⏎ or a click closes the
//! overview and goes there, esc / ⌥W ⇥ close it.
//!
//! Live like the sidebar: the agent-state and focus Darwin notices wake a
//! debounced re-read, a 5 s safety net besides, the spinner's clock only
//! while a spinner is on screen, the insight worker's result when it lands
//! and the capture worker's (the first frame never waits for either:
//! [`feed`]); nothing runs while it is closed (it is a popup process).
//! Read-only: no `@agent_key` writes.
//!
//! ```text
//! agent-ui overview --client <tty>
//! agent-ui overview --once <W>x<H> [--client <tty>] [--plain]
//! ```

pub mod capture;
pub mod feed;
pub mod grid;
pub mod md;
pub mod model;
pub mod nav;
pub mod render;
pub mod shelf;
pub mod tile;
pub mod timeline;

use crate::actions::Actions;
use crate::menu::keys::{KeyReader, ESC_WAIT};
use crate::sidebar::layout::Target;
use crate::sidebar::notice::{self, Notices};
use crate::sidebar::term;
use crate::sidebar::{FALLBACK, SPIN_EVERY, TICK};
use crate::text;
use crate::tmux::{Snapshot, Tmux, Window};
use crate::view::ViewModel;
use feed::{Content, Events};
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

/// The frame's options: what the feed read from tmux (`base`) at spinner
/// frame `spin` and clock `now`, the header's message, the peek.
fn opts(base: &render::Opts, spin: usize, now: f64, msg: Option<String>, peek: Option<String>) -> render::Opts {
    render::Opts { spin, now: Some(now), clock: text::clock_hm(now as i64), msg, peek, ..base.clone() }
}

/// The snapshot's rows for `keys` (each window once).
fn windows_of(snap: &Snapshot, keys: &[String]) -> Vec<Window> {
    keys.iter().filter_map(|k| snap.windows.iter().find(|w| &w.id == k).cloned()).collect()
}

/// `--once`: one frame of the live server, read-only (the insight read in
/// place, as `sidebar --once` does, and the tails captured: a one-shot may
/// wait for them).
fn once(tmux: Tmux, a: &Args, w: u16, h: u16) -> ExitCode {
    let mut feed = feed::Feed::bare(tmux.clone(), a.client.clone(), crate::insight::Insights::off());
    feed.core.git.branch_wait = Duration::from_millis(500);
    feed.core.snapshot = feed.core.tmux.snapshot();
    let (mut view, base) = feed.build();
    crate::sidebar::activity::Activity::home().apply(&mut view);
    if !crate::insight::disabled() {
        crate::insight::fill(&mut view, &crate::insight::Engine::home().update(&feed.core.snapshot, text::now()));
    }
    let mut content = Content::default();
    feed.content(&view, &mut content);
    for (win, kind, path, prompt) in std::mem::take(&mut content.want_earlier) {
        content.earlier.insert(win, (prompt, capture::earlier_reply(kind, &path).unwrap_or_default()));
    }
    content.set_events(Events::new(crate::events::log_path()).changed().unwrap_or_default());
    let o = opts(&base, 0, text::now(), None, None);
    let mut f = render::layout(&view, &content, w, h, &o);
    if !f.tails.is_empty() {
        content.tails = capture::tails_now(tmux, &windows_of(&feed.core.snapshot, &f.tails));
        f = render::layout(&view, &content, w, h, &o);
    }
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

/// The screen: the view and its content, the selection and peek, the
/// spinner, the frame laid out next, and the frames that reached the
/// screen ([`nav::Shown`]: input resolves against those).
struct Screen {
    view: ViewModel,
    /// What the feed read from tmux besides the view.
    base: render::Opts,
    content: Content,
    here: Option<String>,
    nav: nav::Nav,
    spin: usize,
    frame: render::Frame,
    shown: nav::Shown,
    last: Option<Buffer>,
}

impl Screen {
    fn new(view: ViewModel, base: render::Opts) -> Screen {
        let here = view.cur_win.clone();
        Screen { view, base, content: Content::default(), here, nav: nav::Nav::default(), spin: 0, frame: render::Frame::default(), shown: nav::Shown::default(), last: None }
    }

    fn lay(&mut self) -> io::Result<()> {
        let (w, h) = crossterm::terminal::size()?;
        let o = opts(&self.base, self.spin, text::now(), self.nav.msg.clone(), self.nav.peek.clone());
        self.frame = render::layout(&self.view, &self.content, w, h, &o);
        // (The peeked agent is gone: back to the wall.)
        if self.nav.peek.is_some() && self.frame.peek.is_none() {
            self.nav.peek = None;
        }
        Ok(())
    }

    /// Write the frame when it changed (the terminal gets the cells that
    /// differ); either way it is what is on screen from now on. The
    /// selection settles HERE, on the frame painted: a frame laid out but
    /// never painted (input was pending) must not move it, or a queued ⏎
    /// would act on a tile he never saw selected.
    fn draw(&mut self, term: &mut Term) -> io::Result<()> {
        self.nav.settle(&self.frame, self.here.as_deref());
        let mut buf = Buffer::empty(Rect::new(0, 0, self.frame.width, self.frame.height));
        render::paint(&self.frame, self.nav.sel.as_deref(), &mut buf);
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

    /// The spinner's tick: only the spinner cells of what is on screen
    /// change (no layout, no wrapping, no new frame for input).
    fn respin(&mut self, term: &mut Term) -> io::Result<()> {
        let (Some(f), Some(mut buf)) = (self.shown.frame(), self.last.clone()) else { return Ok(()) };
        if !render::respin(&mut buf, &f.spin_cells(), self.spin) {
            return Ok(());
        }
        let mut wrote = false;
        term.draw(|fr| {
            let b = fr.buffer_mut();
            if b.area == buf.area {
                b.content.clone_from(&buf.content);
                wrote = true;
            }
        })?;
        if wrote {
            self.last = Some(buf);
        }
        Ok(())
    }
}

/// Open to first frame: one snapshot, the view without insight or
/// captures, the frame (`AGENT_UI_OVERVIEW_TRACE=<file>` appends the time
/// it took).
fn interactive(tmux: Tmux, client: String) -> io::Result<()> {
    let t0 = Instant::now();
    let mut feed = feed::Feed::new(tmux.clone(), Some(client.clone()));
    let (view, base) = match feed.load() {
        Some(v) => v,
        None => feed.build(),
    };
    feed.core.git.branch_wait = crate::git::BRANCH_WAIT;
    let actions = Actions::new(tmux);
    let worker = capture::Worker::spawn(actions.clone())?;
    let mut live = Live { actions, client, snap: feed.core.snapshot.clone() };
    let mut s = Screen::new(view, base);
    feed.content(&s.view, &mut s.content);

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
    // After the first frame: the timelines' log.
    let mut events = Events::new(crate::events::log_path());
    let mut relay = false;
    // The spinner's tick (only its cells repaint, [`Screen::respin`]).
    let mut tick = false;
    if let Some(ev) = events.changed() {
        s.content.set_events(ev);
        relay = true;
    }

    let mut reader = KeyReader::new();
    let mut next = Instant::now() + FALLBACK;
    let mut due: Option<Instant> = None;
    let mut spin_at = Instant::now() + SPIN_EVERY;
    let mut generation = feed.insight_generation();
    // The captures: the peek asked for (window, when next), the tails' next.
    let mut peek_at: Option<(String, Instant)> = None;
    let mut tails_at = Instant::now();
    loop {
        let now = Instant::now();
        // Ask the capture worker for what is due.
        match (&s.nav.peek, &peek_at) {
            (Some(k), Some((was, at))) if k == was && now < *at => {}
            (Some(k), _) => {
                if peek_at.as_ref().is_none_or(|(was, _)| was != k) {
                    s.content.peek = None;
                }
                if let Some(w) = windows_of(&feed.core.snapshot, std::slice::from_ref(k)).pop() {
                    let rows = usize::from(s.frame.wall.3.saturating_sub(2)).max(1);
                    worker.ask(capture::Req::Peek(w, rows));
                }
                peek_at = Some((k.clone(), now + capture::PEEK_EVERY));
            }
            (None, _) => {
                peek_at = None;
                s.content.peek = None;
            }
        }
        let reads = !s.frame.tails.is_empty() || !s.content.want_earlier.is_empty();
        if now >= tails_at && reads {
            if !s.frame.tails.is_empty() {
                worker.ask(capture::Req::Tails(windows_of(&feed.core.snapshot, &s.frame.tails)));
            }
            if !s.content.want_earlier.is_empty() {
                worker.ask(capture::Req::Earlier(s.content.want_earlier.clone()));
            }
            tails_at = now + capture::TAILS_EVERY;
        }
        if relay {
            s.lay()?;
            if !term::readable(0, Duration::ZERO)? {
                s.draw(&mut term)?;
            }
        } else if tick {
            s.respin(&mut term)?;
        }
        tick = false;
        let now = Instant::now();
        let mut wake = next.min(due.unwrap_or(next));
        if s.frame.spin {
            wake = wake.min(spin_at);
        }
        if let Some((_, at)) = &peek_at {
            wake = wake.min(*at);
        }
        if reads {
            wake = wake.min(tails_at);
        }
        // Only while the insight worker holds a snapshot: its result.
        if feed.insights.pending() {
            wake = wake.min(now + TICK);
        }
        let (has_input, [noticed, captured]) = sig.wait(0, [notices.fd(), Some(worker.fd())], wake.saturating_duration_since(now))?;
        let fired = sig.take();
        if fired.exit {
            return Ok(());
        }
        relay = fired.resize;
        if noticed && notices.drain() > 0 {
            due.get_or_insert(Instant::now() + notice::DEBOUNCE);
        }
        if captured {
            for g in worker.take() {
                match g {
                    capture::Got::Peek(k, Some(lines)) if s.nav.peek.as_deref() == Some(k.as_str()) => s.content.peek = Some((k, lines)),
                    capture::Got::Peek(..) => {}
                    capture::Got::Tails(m) => s.content.tails.extend(m),
                    capture::Got::Earlier(m) => {
                        s.content.earlier.extend(m);
                        feed.content(&s.view, &mut s.content);
                    }
                }
                relay = true;
            }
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
            if let Some((view, base)) = feed.load() {
                s.view = view;
                s.base = base;
                feed.content(&s.view, &mut s.content);
            }
            if let Some(ev) = events.changed() {
                s.content.set_events(ev);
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
            feed.content(&s.view, &mut s.content);
            relay = true;
        }
        if s.frame.spin && now >= spin_at {
            s.spin = s.spin.wrapping_add(1);
            spin_at = now + SPIN_EVERY;
            tick = true;
        }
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
