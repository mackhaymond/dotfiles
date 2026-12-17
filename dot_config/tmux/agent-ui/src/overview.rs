//! `agent-ui overview`: one full-screen view of every agent, in place of
//! the window he is on (⌥W ⇥); his sidebar stays beside it.
//!
//! THE DECK (herdr's board and overview as the reference): who needs him
//! and who is working, as cards in a grid that fills the panel (1 wide, 2
//! side by side, 2x2, 3x2 or 2x3 by aspect), needs-you first, each with
//! the question or what it is doing now (wrapped), its ETR, a bar to its %
//! and its children; the most urgent on a NEXT MOVE banner; when each will
//! land, on a strip from now to an hour out; the unseen finishes and the
//! idle ones as smaller cards in a low band (the start of the last reply,
//! how long ago), or the whole grid when nobody works. Short of room the
//! cards go compact first, then the oldest idle ones fold into a `+N` line
//! of letters ([`model`], [`card`], [`strip`], [`render`]). Never any
//! pane's contents.
//!
//! Shapes (the cards' state rules, the bars, the underlines, the strip's
//! axis) are pictures when the terminal can show them ([`pics`]: WezTerm's
//! inline images, through tmux's passthrough out of the popup), drawn over
//! cells that already carry a glyph fallback; `AGENT_UI_OVERVIEW_IMG=0`
//! keeps the glyphs.
//!
//! Opening: a full-screen popup, `display-popup -E -B -w 100% -h 100%`
//! running this. Inside ([`nav`]): ← → ↑ ↓ move through the grid as drawn
//! (↑ ↓ cross between bands), ⇥ walks every card, a letter selects its
//! agent's card (goes straight there when it has none), ⏎ or a click
//! closes the overview and goes there, esc / ⌥W ⇥ close it.
//!
//! Above the keys, LEFTOVERS ([`leftovers`]): orphan ptys and tabless
//! Claude sessions, things no open tab owns; ⇧X cleans up those proven
//! orphaned after a y/n. On the keys' row, the MACHINE line ([`machine`]):
//! CPU, memory, battery. `/` opens a one-line prompt there whose text goes
//! to the `route` CLI byte for byte ([`route`]), its answer shown on the
//! same row.
//!
//! Live like the sidebar: the agent-state and focus Darwin notices wake a
//! debounced re-read, a 5 s safety net besides, and the insight worker's
//! result when it lands (the first frame never waits for it: [`feed`]);
//! the MACHINE line every 2 s and LEFTOVERS every 10 s (redrawn only on a
//! change); nothing runs while it is closed (it is a popup process).
//! Read-only but for ⇧X's kills and `/`'s route: no `@agent_key` writes.
//!
//! ```text
//! agent-ui overview --client <tty>
//! agent-ui overview --once <W>x<H> [--client <tty>] [--plain] [--pics <dir>]
//! ```
//!
//! `--pics <dir>`: the frame's pictures as PNGs (a 14 x 32 px cell), one
//! file each, named by kind and cells.

pub mod card;
pub mod feed;
pub mod leftovers;
pub mod machine;
pub mod model;
pub mod nav;
pub mod pics;
pub mod render;
pub mod route;
pub mod strip;

use crate::actions::Actions;
use crate::menu::keys::{KeyReader, ESC_WAIT};
use crate::sidebar::layout::Target;
use crate::sidebar::notice::{self, Notices};
use crate::sidebar::term;
use crate::sidebar::{FALLBACK, TICK};
use crate::text;
use crate::tmux::{Snapshot, Tmux};
use crate::view::ViewModel;
use feed::Content;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::io::{self, BufWriter, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: agent-ui overview --client <tty>
       agent-ui overview --once <W>x<H> [--client <tty>] [--plain] [--pics <dir>]";

#[derive(Debug, Default, PartialEq)]
struct Args {
    client: Option<String>,
    once: Option<(u16, u16)>,
    plain: bool,
    pics: Option<String>,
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
            "--pics" => a.pics = Some(it.next().ok_or("--pics needs a directory")?.clone()),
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

/// The frame's options: what the feed read from tmux (`base`) at clock
/// `now`, the header's message, the selection asked for, the client's own
/// window.
fn opts(base: &render::Opts, now: f64, msg: Option<String>, sel: Option<String>, here: Option<String>) -> render::Opts {
    render::Opts { now: Some(now), clock: text::clock_hm(now as i64), msg, sel, here, ..base.clone() }
}

/// `--once`: one frame of the live server, read-only (the insight read in
/// place, as `sidebar --once` does).
fn once(tmux: Tmux, a: &Args, w: u16, h: u16) -> ExitCode {
    let mut feed = feed::Feed::bare(tmux.clone(), a.client.clone(), crate::insight::Insights::off());
    feed.core.snapshot = feed.core.tmux.snapshot();
    let (mut view, base) = feed.build();
    crate::sidebar::activity::Activity::home().apply(&mut view);
    if !crate::insight::disabled() {
        crate::insight::fill(&mut view, &crate::insight::Engine::home().update(&feed.core.snapshot, text::now()));
    }
    let mut content = Content::default();
    feed.content(&view, &mut content);
    // (Two samples a moment apart: the CPU's share needs a span.)
    feed.sampler.sample();
    std::thread::sleep(Duration::from_millis(250));
    feed.sampler.force();
    feed.extras(&mut content, true);
    let o = opts(&base, text::now(), None, None, view.cur_win.clone());
    let f = render::layout(&view, &content, w, h, &o);
    let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
    render::paint(&f, &mut buf);
    if let Some(dir) = &a.pics {
        if let Err(e) = dump_pics(&f, dir) {
            eprintln!("agent-ui overview: {dir}: {e}");
            return ExitCode::from(1);
        }
    }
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

/// `f`'s pictures as PNGs in `dir` at a 14 x 32 px cell (Mack's), named
/// `NN-kind-XxY-WxH.png`.
fn dump_pics(f: &render::Frame, dir: &str) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (i, p) in f.pics.iter().enumerate() {
        let kind = match p.pic {
            pics::Pic::Rule(_) => "rule",
            pics::Pic::Bar { .. } => "bar",
            pics::Pic::Axis { .. } => "axis",
        };
        std::fs::write(format!("{dir}/{i:02}-{kind}-{}x{}-{}x{}.png", p.x, p.y, p.w, p.h), pics::png(p, 14, 32))?;
    }
    Ok(())
}

/// Where the pictures go on the client: the cell's pixels (the terminal's,
/// else tmux's `#{client_cell_width}`), the popup's offset on it, and
/// whether tmux's passthrough carries them. None: no cell size, pictures
/// off.
fn surface(tmux: &Tmux, client: &str, w: u16, h: u16) -> Option<pics::Surface> {
    let q = tmux
        .run(&["display-message", "-p", "-c", client, "#{client_cell_width} #{client_cell_height} #{client_width} #{client_height}"])
        .ok()
        .and_then(|o| pics::parse_client(&o.stdout));
    let (cw, ch) = pics::cell_px().or(q.map(|(a, b, _, _)| (a, b)))?;
    let off = q.map_or((0, 0), |(_, _, c, r)| pics::popup_off(c, r, w, h));
    Some(pics::Surface { cw, ch, off, tmux: std::env::var_os("TMUX").is_some() })
}

/// The real effects: the core's [`Actions`] against the latest snapshot
/// (the same calls a sidebar click makes, `App::click`). A pending space's
/// claude opens in a popup of its own, which tmux refuses while this one is
/// up: `space.sh pending-popup` waits for this process to exit first.
struct Live {
    actions: Actions,
    tmux: Tmux,
    client: String,
    snap: Snapshot,
    /// A route in flight: its outcome arrives here.
    routing: Option<std::sync::mpsc::Receiver<route::Outcome>>,
    /// ⇧X's cleanup in flight: how it went arrives here, its thread.
    cleaning: Option<(std::sync::mpsc::Receiver<(render::Tone, String)>, std::thread::JoinHandle<()>)>,
    /// ⇧X killed something: read LEFTOVERS again now.
    reread: bool,
    /// Wakes the loop when one of those lands (`bell.0` is rung, `bell.1`
    /// waited on); None: the loop looks every [`TICK`].
    bell: Option<(UnixStream, UnixStream)>,
    /// The terminal, and the pictures' surface is on (a press drawn over
    /// the frame keeps them).
    term: Option<Term>,
    with_pics: bool,
    /// A press was drawn: the next frame is written whole.
    pressed: bool,
}

impl Drop for Live {
    /// A cleanup is never cut in the middle of a pty: the frame stays, saying
    /// so, until it is done (dropped before the [`TermGuard`]).
    fn drop(&mut self) {
        let Some((_, t)) = self.cleaning.take() else { return };
        if !t.is_finished() {
            let _ = self.finishing();
        }
        let _ = t.join();
    }
}

/// The bell's two ends, neither ever blocking.
fn bell() -> Option<(UnixStream, UnixStream)> {
    let (a, b) = UnixStream::pair().ok()?;
    a.set_nonblocking(true).ok()?;
    b.set_nonblocking(true).ok()?;
    Some((a, b))
}

impl Live {
    /// "finishing the cleanup…" on the last row, over the frame on screen.
    fn finishing(&mut self) -> io::Result<()> {
        let Some(term) = self.term.as_mut() else { return Ok(()) };
        let size = term.size()?;
        let mut row = Buffer::empty(Rect::new(0, size.height.saturating_sub(1), size.width, size.height.min(1)));
        render::last_row(&mut row, "finishing the cleanup…");
        let area = row.area;
        let cells = row.content.iter().enumerate().map(|(i, c)| (area.x + i as u16, area.y, c));
        let b = term.backend_mut();
        ratatui::backend::Backend::draw(b, cells)?;
        ratatui::backend::Backend::flush(b)
    }

    /// What a thread calls once its answer is sent.
    fn ring(&self) -> impl FnOnce() + Send + 'static {
        let tx = self.bell.as_ref().and_then(|b| b.0.try_clone().ok());
        move || {
            if let Some(mut tx) = tx {
                let _ = tx.write_all(b"!");
            }
        }
    }

    /// Something is out whose landing the loop must notice by looking.
    fn looking(&self) -> bool {
        self.bell.is_none() && (self.routing.is_some() || self.cleaning.is_some())
    }

    /// How the cleanup went, once it is done.
    fn cleaned(&mut self) -> Option<(render::Tone, String)> {
        use std::sync::mpsc::TryRecvError;
        let r = match self.cleaning.as_ref()?.0.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => (render::Tone::Bad, "the cleanup's thread died".into()),
        };
        self.cleaning = None;
        self.reread = true;
        Some(r)
    }

    /// Route's outcome, once it is back.
    fn routed(&mut self) -> Option<route::Outcome> {
        let rx = self.routing.as_ref()?;
        let o = match rx.try_recv() {
            Ok(o) => o,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => route::Outcome::Failed("route's thread died".into()),
        };
        self.routing = None;
        Some(o)
    }
}

impl nav::Effects for Live {
    fn route(&mut self, text: &str) -> Result<(), String> {
        if self.routing.is_some() {
            return Err("still routing the last one".into());
        }
        let Some(bin) = route::binary() else { return Err("route not found (~/.local/bin/route)".into()) };
        self.routing = Some(route::start(bin, Some(self.client.clone()), text.to_string(), self.ring()));
        Ok(())
    }

    fn clean(&mut self, items: &[(String, String)]) -> (render::Tone, String) {
        clean_up(&self.tmux, items)
    }

    fn clean_start(&mut self, items: &[(String, String)]) -> Option<(render::Tone, String)> {
        let (tx, rx) = std::sync::mpsc::channel();
        let (tmux, items, ring) = (self.tmux.clone(), items.to_vec(), self.ring());
        let t = std::thread::spawn(move || {
            let _ = tx.send(clean_up(&tmux, &items));
            ring();
        });
        self.cleaning = Some((rx, t));
        None
    }

    fn press(&mut self, f: &render::Frame, hit: Option<&render::Hit>) {
        let Some(term) = self.term.as_mut() else { return };
        let mut buf = Buffer::empty(Rect::new(0, 0, f.width, f.height));
        render::paint(f, &mut buf);
        if self.with_pics {
            // (The pressed card's pictures go with its cells: glyphs there,
            // the rest as it is on screen.)
            let glyphs = buf.clone();
            render::paint_pics(f, &mut buf);
            if let Some(h) = hit {
                for y in h.y..h.y.saturating_add(h.h).min(f.height) {
                    for x in h.x..h.x.saturating_add(h.w).min(f.width) {
                        buf[(x, y)] = glyphs[(x, y)].clone();
                    }
                }
            }
        }
        render::press(hit, &mut buf);
        self.pressed = true;
        let _ = term.draw(|t| {
            let b = t.buffer_mut();
            if b.area == buf.area {
                b.content.clone_from(&buf.content);
            }
        });
    }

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

/// ⇧X's cleanup: how it went, in a line.
fn clean_up(tmux: &Tmux, items: &[(String, String)]) -> (render::Tone, String) {
    let (n, skipped) = leftovers::clean(tmux, items, &leftovers::LiveAlive);
    let did = format!("cleaned up {n} pty{}", if n == 1 { "" } else { "s" });
    if skipped.is_empty() {
        (render::Tone::Good, did)
    } else {
        (if n > 0 { render::Tone::Warn } else { render::Tone::Bad }, format!("{did}; left: {}", skipped.join(" · ")))
    }
}

/// One read's input, in order: keys, or a bracketed paste's text.
enum Input {
    Keys(Vec<crate::menu::keys::Key>),
    Paste(String),
}

/// `chunks` into `evs`: their key bytes through `reader` (a paste first
/// flushes what the reader held: it came before it).
fn input(chunks: Vec<nav::Chunk>, reader: &mut KeyReader, evs: &mut Vec<Input>) {
    for c in chunks {
        match c {
            nav::Chunk::Keys(b) => evs.push(Input::Keys(reader.feed(&crate::review::arrows(&b)))),
            nav::Chunk::Paste(t) => {
                evs.push(Input::Keys(reader.flush()));
                evs.push(Input::Paste(t));
            }
        }
    }
}

/// Raw mode, the alternate screen, SGR mouse, bracketed paste, no cursor;
/// undone on drop.
struct TermGuard;

impl TermGuard {
    fn enter() -> io::Result<TermGuard> {
        crossterm::terminal::enable_raw_mode()?;
        let g = TermGuard;
        let mut o = io::stdout().lock();
        o.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[?1000h\x1b[?1006h\x1b[?2004h")?;
        o.flush()?;
        Ok(g)
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let mut o = io::stdout().lock();
        let _ = o.write_all(b"\x1b[?2004l\x1b[?1006l\x1b[?1000l\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = o.flush();
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

type Term = ratatui::Terminal<ratatui::backend::CrosstermBackend<BufWriter<io::Stdout>>>;

/// The screen: the view and its content, the selection, the frame laid
/// out next, and the frames that reached the screen ([`nav::Shown`]: input
/// resolves against those).
struct Screen {
    view: ViewModel,
    /// What the feed read from tmux besides the view.
    base: render::Opts,
    content: Content,
    here: Option<String>,
    nav: nav::Nav,
    frame: render::Frame,
    shown: nav::Shown,
    last: Option<Buffer>,
    /// The picture layer's surface (None: glyphs only), and the pictures
    /// on screen.
    surface: Option<pics::Surface>,
    on_screen: Vec<pics::Placed>,
    /// Put every picture again at the next draw, changed or not: tmux
    /// redraws the popup's cells (dropping the pictures) on routine events
    /// it never tells this process about ([`pics`], WHY THEY FLASH), so each
    /// new snapshot and fallback tick restores them.
    repics: bool,
}

impl Screen {
    fn new(view: ViewModel, base: render::Opts) -> Screen {
        let here = view.cur_win.clone();
        Screen {
            view,
            base,
            content: Content::default(),
            here,
            nav: nav::Nav::default(),
            frame: render::Frame::default(),
            shown: nav::Shown::default(),
            last: None,
            surface: None,
            on_screen: Vec::new(),
            repics: false,
        }
    }

    fn lay(&mut self) -> io::Result<()> {
        let (w, h) = crossterm::terminal::size()?;
        // The scrolls move from the last frame's only as far as needed; the
        // landings from where they were drawn ([`strip::settle`]).
        let o = render::Opts {
            offs: self.frame.offs,
            landing: self.frame.landing.clone(),
            bottom: self.nav.bottom.clone(),
            ..opts(&self.base, text::now(), self.nav.msg.clone(), self.nav.sel.clone(), self.here.clone())
        };
        self.frame = render::layout(&self.view, &self.content, w, h, &o);
        Ok(())
    }

    /// Write the frame when it changed (the terminal gets the cells that
    /// differ); either way it is what is on screen from now on. The
    /// selection settles HERE, on the frame painted: a frame laid out but
    /// never painted (input was pending) must not move it, or a queued ⏎
    /// would act on a card he never saw selected.
    ///
    /// The pictures ([`pics`]) after the cells: those that went or moved
    /// are wiped (their cells written again from the new frame: a written
    /// cell drops the picture it carried, and the diff never writes the
    /// blank cells under one), then the new ones and any a wipe touched are
    /// put. So is any kept picture whose cells the diff rewrote (a card's
    /// ground changes with the selection: the cells under its pictures are
    /// written again, which drops them). Another size: every picture again
    /// (the screen was cleared); so too after a new snapshot or a fallback
    /// tick ([`Screen::repics`]).
    fn draw(&mut self, term: &mut Term) -> io::Result<()> {
        self.nav.settle(&self.frame);
        let mut buf = Buffer::empty(Rect::new(0, 0, self.frame.width, self.frame.height));
        let paint = |f: &render::Frame, b: &mut Buffer, pics: bool| if pics { render::paint_pics(f, b) } else { render::paint(f, b) };
        let with = self.surface.is_some();
        paint(&self.frame, &mut buf, with);
        let resized = self.last.as_ref().is_none_or(|l| l.area != buf.area);
        if self.last.as_ref() != Some(&buf) {
            term.draw(|f| {
                let b = f.buffer_mut();
                if b.area == buf.area {
                    b.content.clone_from(&buf.content);
                } else {
                    paint(&self.frame, b, with);
                }
            })?;
        }
        if let Some(s) = self.surface {
            let new = &self.frame.pics;
            let old = if resized { Vec::new() } else { std::mem::take(&mut self.on_screen) };
            let (gone, mut put) = pics_plan(&old, new, std::mem::take(&mut self.repics));
            if let Some(last) = self.last.as_ref().filter(|_| !resized) {
                let again: Vec<pics::Placed> = rewritten(last, &buf, new).into_iter().filter(|p| !put.contains(p)).collect();
                put.extend(again);
            }
            if !gone.is_empty() {
                let cells = gone.iter().flat_map(|p| (p.y..p.y + p.h).flat_map(move |y| (p.x..p.x + p.w).map(move |x| (x, y)))).filter_map(|(x, y)| buf.cell((x, y)).map(|c| (x, y, c)));
                ratatui::backend::Backend::draw(term.backend_mut(), cells)?;
            }
            if !put.is_empty() || !gone.is_empty() {
                pics::emit(term.backend_mut(), &put, s)?;
            }
            self.on_screen = new.clone();
        }
        self.last = Some(buf);
        self.shown.show(self.frame.clone(), Instant::now());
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
    let actions = Actions::new(tmux.clone());
    let live = Live { actions, tmux, client, snap: feed.core.snapshot.clone(), routing: None, cleaning: None,
        reread: false, bell: bell(), term: None, with_pics: false, pressed: false };
    let mut s = Screen::new(view, base);
    feed.content(&s.view, &mut s.content);
    // (The machine's first sample: CPU % from the next. LEFTOVERS are
    // read at the first tick, after the first frame.)
    s.content.machine = feed.sampler.sample();
    let mut tick = Instant::now() + Duration::from_millis(300);
    let want_pics = pics::wanted();
    let size = crossterm::terminal::size()?;
    if want_pics {
        s.surface = surface(&feed.core.tmux, &live.client, size.0, size.1);
    }

    let sig = term::Signals::install()?;
    let notices = Notices::register(&notice::names());
    let _guard = TermGuard::enter()?;
    // (Rebound after the guard, so dropped before it: a cleanup still out is
    // waited for on this screen, not a blank one.)
    let mut live = live;
    let mut term: Term = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(BufWriter::with_capacity(1 << 16, io::stdout())))?;
    s.lay()?;
    s.draw(&mut term)?;
    live.term = Some(term);
    if let Ok(p) = std::env::var("AGENT_UI_OVERVIEW_TRACE") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "first_frame_us {}", t0.elapsed().as_micros());
        }
    }
    let mut relay = false;
    let mut reader = KeyReader::new();
    let mut paste = nav::PasteSplit::default();
    let mut next = Instant::now() + FALLBACK;
    let mut due: Option<Instant> = None;
    let mut generation = feed.insight_generation();
    loop {
        if relay {
            s.lay()?;
            if std::mem::take(&mut live.pressed) {
                s.last = None;
            }
            if !term::readable(0, Duration::ZERO)? {
                if let Some(t) = live.term.as_mut() {
                    s.draw(t)?;
                }
            }
        }
        let now = Instant::now();
        let mut wake = next.min(due.unwrap_or(next));
        // A landing still walking to its place: the next step's frame.
        let walk = s.frame.settling.then(|| now + Duration::from_secs_f64(strip::STEP));
        if let Some(w) = walk {
            wake = wake.min(w);
        }
        // Only while the insight worker holds a snapshot: its result. (A
        // route or a cleanup rings the bell.)
        if feed.insights.pending() || live.looking() {
            wake = wake.min(now + TICK);
        }
        wake = wake.min(tick);
        // A paste whose end marker never came, a held marker prefix: their
        // timeout.
        if let Some(d) = paste.deadline() {
            wake = wake.min(d);
        }
        live.with_pics = s.surface.is_some();
        let rung = live.bell.as_ref().map(|b| b.1.as_raw_fd());
        let (has_input, [noticed, rang]) = sig.wait(0, [notices.fd(), rung], wake.saturating_duration_since(now))?;
        let fired = sig.take();
        if fired.exit {
            return Ok(());
        }
        relay = fired.resize || walk.is_some_and(|w| Instant::now() >= w);
        if fired.resize && want_pics {
            let (w, h) = crossterm::terminal::size()?;
            s.surface = surface(&feed.core.tmux, &live.client, w, h);
        }
        if let Some((_, rx)) = live.bell.as_mut().filter(|_| rang) {
            let _ = io::Read::read(rx, &mut [0u8; 16]);
        }
        if noticed && notices.drain() > 0 {
            due.get_or_insert(Instant::now() + notice::DEBOUNCE);
        }
        let mut evs: Vec<Input> = Vec::new();
        if has_input {
            let Some(data) = term::read_stdin()? else { return Ok(()) };
            // Bracketed pastes split off first (their text never reaches
            // the key reader: a pasted newline is no ⏎). A read that ended
            // mid-sequence (or on a bare ESC), or inside a paste, waits
            // ESC_WAIT for the rest; only silence makes a lone ESC "esc".
            input(paste.feed(&data, Instant::now()), &mut reader, &mut evs);
            for _ in 0..64 {
                if !(reader.pending() || paste.open()) || !term::readable(0, ESC_WAIT)? {
                    break;
                }
                match term::read_stdin()? {
                    Some(more) => input(paste.feed(&more, Instant::now()), &mut reader, &mut evs),
                    None => return Ok(()),
                }
            }
        }
        input(paste.expire(Instant::now()), &mut reader, &mut evs);
        if !evs.is_empty() {
            evs.push(Input::Keys(reader.flush()));
            live.snap = feed.core.snapshot.clone();
            for ev in evs {
                match ev {
                    // Against the frame ON SCREEN (s.shown), not s.frame.
                    Input::Keys(keys) => {
                        if !keys.is_empty() && s.nav.handle(&keys, &s.shown, Instant::now(), &mut live) {
                            return Ok(());
                        }
                    }
                    Input::Paste(t) => s.nav.paste(&t),
                }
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
            due = None;
            next = Instant::now() + FALLBACK;
            relay = true;
            // A notice (an option set: tmux just redrew this popup) or the
            // fallback tick: restore any picture a redraw dropped.
            s.repics = true;
        }
        if let Some((tone, said)) = live.cleaned() {
            s.nav.cleaned(tone, said);
            relay = true;
        }
        // The MACHINE line and LEFTOVERS (each on its own clock; right
        // away after a cleanup).
        if now >= tick || live.reread {
            if feed.extras(&mut s.content, std::mem::take(&mut live.reread)) {
                relay = true;
            }
            tick = Instant::now() + machine::EVERY;
        }
        if let Some(o) = live.routed() {
            s.nav.routed(o);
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
    }
}

/// The pictures to wipe and to put going from `old` to `new`: wipe those
/// gone (or moved: a placement is its picture and its cells); put those new,
/// and any kept one whose cells a wipe touches.
fn pics_diff(old: &[pics::Placed], new: &[pics::Placed]) -> (Vec<pics::Placed>, Vec<pics::Placed>) {
    let gone: Vec<pics::Placed> = old.iter().filter(|p| !new.contains(p)).cloned().collect();
    let meets = |a: &pics::Placed, b: &pics::Placed| a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
    let put = new.iter().filter(|p| !old.contains(p) || gone.iter().any(|g| meets(g, p))).cloned().collect();
    (gone, put)
}

/// [`pics_diff`], except that with `all` (restoring after a redraw tmux
/// never reported, [`Screen::repics`]) every picture of `new` is put.
fn pics_plan(old: &[pics::Placed], new: &[pics::Placed], all: bool) -> (Vec<pics::Placed>, Vec<pics::Placed>) {
    let (gone, put) = pics_diff(old, new);
    (gone, if all { new.to_vec() } else { put })
}

/// The pictures of `pics` whose cells differ between `last` and `buf`: the
/// diff writes those cells again, which drops the picture on them.
fn rewritten(last: &Buffer, buf: &Buffer, pics: &[pics::Placed]) -> Vec<pics::Placed> {
    pics.iter().filter(|p| (p.y..p.y + p.h).any(|y| (p.x..p.x + p.w).any(|x| last.cell((x, y)) != buf.cell((x, y))))).cloned().collect()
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
        let a = parse_args(&s(&["--once", "197x62", "--pics", "/tmp/x"])).unwrap();
        assert_eq!(a.pics.as_deref(), Some("/tmp/x"));
    }

    #[test]
    fn pictures_that_went_are_wiped_and_new_ones_put() {
        use crate::sidebar::layout::Ink;
        let p = |x: u16, y: u16, done: u16| pics::Placed { x, y, w: 10, h: 1, pic: pics::Pic::Bar { done: Some(done), pace: None, hue: Ink::Pal("blue") } };
        let rule = pics::Placed { x: 0, y: 0, w: 1, h: 6, pic: pics::Pic::Rule(Ink::Pal("blue")) };
        // Nothing changed: nothing.
        let (g, put) = pics_diff(&[p(2, 3, 400), rule.clone()], &[p(2, 3, 400), rule.clone()]);
        assert!(g.is_empty() && put.is_empty());
        // A bar's % moved: the old one wiped, the new put; the rule stays.
        let (g, put) = pics_diff(&[p(2, 3, 400), rule.clone()], &[p(2, 3, 450), rule.clone()]);
        assert_eq!((g, put), (vec![p(2, 3, 400)], vec![p(2, 3, 450)]));
        // A card moved under a kept picture's cells: that one put again.
        let wide = pics::Placed { x: 0, y: 2, w: 30, h: 1, pic: pics::Pic::Bar { done: None, pace: None, hue: Ink::Pal("blue") } };
        let (g, put) = pics_diff(&[rule.clone(), wide.clone()], &[wide.clone()]);
        assert_eq!((g.len(), put.len()), (1, 1));
        // First frame: everything put.
        assert_eq!(pics_diff(&[], &[rule.clone()]).1, vec![rule.clone()]);
        // Restoring after a redraw tmux never reported: every picture put,
        // the changed ones' old places still wiped; without it, only changes.
        let (g, put) = pics_plan(&[p(2, 3, 400), rule.clone()], &[p(2, 3, 450), rule.clone()], true);
        assert_eq!((g, put), (vec![p(2, 3, 400)], vec![p(2, 3, 450), rule.clone()]));
        assert_eq!(pics_plan(&[rule.clone()], &[rule.clone()], true).1, vec![rule.clone()]);
        assert!(pics_plan(&[rule.clone()], &[rule.clone()], false).1.is_empty());
        // The same pictures, a card's ground changed under the rule (the
        // selection moved): the rule is put again, the bar elsewhere not.
        let area = Rect::new(0, 0, 20, 8);
        let (a, mut b) = (Buffer::empty(area), Buffer::empty(area));
        b[(0, 2)].set_bg(ratatui::style::Color::Red);
        assert_eq!(rewritten(&a, &b, &[rule.clone(), p(2, 7, 400)]), vec![rule]);
    }
}
