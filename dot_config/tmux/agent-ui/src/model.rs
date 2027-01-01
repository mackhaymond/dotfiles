//! The agent model as the UIs draw it: count buckets, colours and glyphs,
//! the words, and the NEEDS YOU order. NOTHING here decides a status: every
//! one is a verdict of the shared `agent_state` library (contract section 3),
//! derived over agent-ui's own snapshot ([`crate::status`]) and read off
//! [`Window::rec`]; this module only maps those verdicts onto the sidebar's
//! buckets ([`Cat::of_show`]), colours, marks and words.

use crate::tmux::Window;
use agent_state::verdict::ShowValue;
use std::collections::HashSet;

/// Sessions never shown as spaces or agents (agent-roster.py `HIDDEN`); the
/// stash (`HOLD`) is shown separately, as `parked`. Exact name match.
/// (`master`: the master agent's session. Its window is kept apart by its own
/// option, [`crate::tmux::Snapshot::master`]; this holds for the moment
/// before that is set.)
pub const HIDDEN: [&str; 4] = ["agents", "scratch", "btop-popup", MASTER];
/// The master agent's session (master.sh's).
pub const MASTER: &str = "master";
/// What a NEEDS YOU stamp reads when the window has none: the library's
/// `returned` sort key for a missing `since` (it sorts last in its tier).
pub const NO_STAMP: &str = "9999999999";

/// The count bucket of a window (agent-roster.py `CATS`), in display order.
/// `Paused` (docs/agent-pause.md "The paused state") is stopped for a while:
/// not working, not attention, never done; its own bucket, after working.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Cat {
    Failed,
    NeedsInput,
    Done,
    Working,
    Paused,
    Idle,
}

impl Cat {
    pub const ALL: [Cat; 6] = [Cat::Failed, Cat::NeedsInput, Cat::Done, Cat::Working, Cat::Paused, Cat::Idle];

    /// The CATS name ("failed", "needs-input", "done", "working", "paused", "idle").
    pub fn name(self) -> &'static str {
        match self {
            Cat::Failed => "failed",
            Cat::NeedsInput => "needs-input",
            Cat::Done => "done",
            Cat::Working => "working",
            Cat::Paused => "paused",
            Cat::Idle => "idle",
        }
    }

    /// agent-roster.py `CAT_GLYPH`: the state SHAPE (✕ ◉ ✓ ◐ ⏸ ○).
    pub fn glyph(self) -> &'static str {
        match self {
            Cat::Failed => "✕",
            Cat::NeedsInput => "◉",
            Cat::Done => "✓",
            Cat::Working => "◐",
            Cat::Paused => PAUSED_GLYPH,
            Cat::Idle => "○",
        }
    }

    /// agent-roster.py `CAT_HUE`: the static colour of a count token / log
    /// line. (A live agent's mark uses [`dot_color`], which pulses.)
    pub fn hue(self) -> &'static str {
        match self {
            Cat::Failed => "red",
            Cat::NeedsInput => "yellow",
            Cat::Done => "green",
            Cat::Working => "pink",
            Cat::Paused => PAUSED_HUE,
            Cat::Idle => "overlay",
        }
    }

    /// The bucket of the library's `show` verdict: failed, needs-you
    /// (`NeedsInput`, loud or seen), working, paused and limited (`Paused`:
    /// the limit is told apart by its mark), done, idle; None for no record.
    pub fn of_show(show: ShowValue) -> Option<Cat> {
        match show {
            ShowValue::Failed => Some(Cat::Failed),
            ShowValue::NeedsYou => Some(Cat::NeedsInput),
            ShowValue::Working => Some(Cat::Working),
            ShowValue::Limited | ShowValue::Paused => Some(Cat::Paused),
            ShowValue::Done => Some(Cat::Done),
            ShowValue::Idle => Some(Cat::Idle),
            ShowValue::None => None,
        }
    }

    /// The bucket's rank (agent-roster.py `rank`'s numbers): 0 failed, 1
    /// needs-input, 2 done, 3 working, 4 any other agent state, 9 none.
    pub fn rank(c: Option<Cat>) -> u8 {
        match c {
            Some(Cat::Failed) => 0,
            Some(Cat::NeedsInput) => 1,
            Some(Cat::Done) => 2,
            Some(Cat::Working) => 3,
            Some(_) => 4,
            None => 9,
        }
    }

    /// The bucket of a bare state word (no workflow/cua flags), for event-log
    /// lines: failed/needs-input/done/paused as themselves, running →
    /// working, any other non-empty state (unknown ones included) → idle.
    pub fn of_state(state: &str) -> Option<Cat> {
        match state {
            "failed" => Some(Cat::Failed),
            "needs-input" => Some(Cat::NeedsInput),
            "done" => Some(Cat::Done),
            "running" => Some(Cat::Working),
            "paused" => Some(Cat::Paused),
            "" => None,
            _ => Some(Cat::Idle),
        }
    }
}

/// A paused agent's mark and colour, the same on every surface (the tab,
/// the sidebar, the menus, CuaNotch's row): `⏸` in electric violet
/// (`violet`, `#7f6bff`; it was lavender, which Mack found too tame).
pub const PAUSED_GLYPH: &str = "⏸";
pub const PAUSED_HUE: &str = "violet";

/// A RATE-LIMITED agent's mark and colour (docs/agent-roster.md "Rate-
/// limited agents"): a paused agent with a reason, `@agent_limit` set. The
/// mark is nf-md-timer_sand (U+F13AB) in peach (`#fab387`), whether the
/// limit still holds or has lifted (the words tell those apart: "limit ·
/// resets 1:00 AM" / "limit lifted · ⏎ resume"). Provisional: it MUST match
/// the tmux tab's limit glyph and colour (agent-tab-indicator.sh) and
/// CuaNotch's palette (Sources/Constants.swift, dev/check-invariants); change
/// all three together.
pub const LIMIT_GLYPH: &str = "\u{F13AB}";
pub const LIMIT_HUE: &str = "peach";

/// How long after `resets_at` a limited agent becomes eligible for a resume:
/// agent-pause.py's `LIMIT_GRACE` (its `limit_eligible` and `limit-resume`:
/// the grace lets Claude's own auto-continue go first, so there is no double
/// prompt). Change both together.
pub const LIMIT_GRACE: i64 = 120;

/// A reset further than this from now (either way) is not believed: it is
/// read as unknown, never drawn (a huge value would not even format).
pub const LIMIT_HORIZON: i64 = 400 * 86_400;

/// `@agent_limit` (`"<resets_at> <type> <since>"`) and `@agent_limit_lifted`
/// (`<epoch>`), parsed: the indicator's mark of a rate-limited agent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Limit {
    /// When the limit resets (epoch seconds) as written; 0 when written 0
    /// (no reset time: a model limit) or when it would not parse.
    pub resets_at: i64,
    /// The reset word would not parse (junk, a sign, an overflow): unknown,
    /// never a guess.
    pub garbled: bool,
    /// five_hour | seven_day | seven_day_opus | seven_day_sonnet | model |
    /// overage | codex, as written ("" when missing).
    pub kind: String,
    /// When it was marked (epoch seconds), when readable.
    pub since: Option<i64>,
    /// `@agent_limit_lifted`: the limit has passed and the agent waits for
    /// Mack (auto-resume off or deferred). Some(0) for a value that is not
    /// all digits (still lifted).
    pub lifted: Option<i64>,
}

/// Where a limit stands at a moment ([`Limit::stage`]): what every surface
/// says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// `@agent_limit_lifted`: passed, waiting for Mack.
    Lifted,
    /// resets_at written 0: no reset time (a model limit); the indicator's
    /// `@agent_detail` says what it is.
    NoTime,
    /// The reset would not parse, or is more than [`LIMIT_HORIZON`] away.
    Unknown,
    /// Before the reset.
    Resets(i64),
    /// Past the reset, inside [`LIMIT_GRACE`]: native auto-continue goes
    /// first; not resumable yet.
    Resetting,
    /// Past the reset and its grace: resumable (the tick may have deferred
    /// it: a manual pause, the wake grace).
    Passed,
}

impl Limit {
    /// The two raw options → the limit, None unless `@agent_limit` is set
    /// (its presence is what rate-limited means). A reset that would not
    /// parse is [`garbled`](Self::garbled), never a guess.
    pub fn parse(raw: &str, lifted: &str) -> Option<Limit> {
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        let num = |s: &str| Some(s).filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).and_then(|s| s.parse::<i64>().ok());
        let mut it = raw.split_whitespace();
        let reset = it.next().and_then(num);
        let kind = it.next().unwrap_or("").to_string();
        let since = it.next().and_then(num);
        let lifted = Some(lifted.trim()).filter(|s| !s.is_empty()).map(|s| num(s).unwrap_or(0));
        Some(Limit { resets_at: reset.unwrap_or(0), garbled: reset.is_none(), kind, since, lifted })
    }

    /// The reset time as believed at `now`: None when written 0, garbled, or
    /// further than [`LIMIT_HORIZON`].
    pub fn reset_at(&self, now: f64) -> Option<i64> {
        let r = self.resets_at;
        (!self.garbled && r > 0 && (r as f64 - now).abs() <= LIMIT_HORIZON as f64).then_some(r)
    }

    /// Where it stands at `now` ([`Stage`]).
    pub fn stage(&self, now: f64) -> Stage {
        if self.lifted.is_some() {
            return Stage::Lifted;
        }
        match self.reset_at(now) {
            Some(r) if now >= (r + LIMIT_GRACE) as f64 => Stage::Passed,
            Some(r) if now >= r as f64 => Stage::Resetting,
            Some(r) => Stage::Resets(r),
            None if !self.garbled && self.resets_at == 0 => Stage::NoTime,
            None => Stage::Unknown,
        }
    }

    /// A manual resume (`agent-pause.py limit-resume`) is allowed at `now`,
    /// by the script's own rule: lifted, no (believable) reset time (only
    /// Mack can judge it), or `now >= resets_at + LIMIT_GRACE`. The script
    /// decides; this keeps the sidebar from offering what it refuses.
    pub fn resumable(&self, now: f64) -> bool {
        !matches!(self.stage(now), Stage::Resets(_) | Stage::Resetting)
    }
}

/// A parent's children as the library counts them (its record's `kids`:
/// every descendant in its session by the parent links). Its children are
/// folded under its card like native subagents
/// ([`crate::view::ViewModel::kids_split`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Kids {
    pub total: u32,
    /// The WORKING children (`kids.running`: busy `run` or `starting`), the
    /// card's `N working`. An asking or a paused child is not working.
    pub running: u32,
}

/// How many of a parent's children are working ([`Kids::running`]); 0 for
/// any other window.
pub fn kids_running(w: &Window) -> u32 {
    w.kids.map_or(0, |k| k.running)
}

/// How much background work a raised ask (`@agent_ask_bg`, agent-tab-
/// indicator.sh's ASKS WHILE WORK IS OUT) says is out: its second word, when
/// a writer knew it (`1 3`); None for the plain `1` the hook writes today,
/// and for junk.
pub fn ask_bg_count(raw: &str) -> Option<u32> {
    let mut it = raw.split_whitespace();
    it.next()?;
    it.next().and_then(|n| n.parse::<u32>().ok()).filter(|&n| n > 0)
}

/// A NEEDS YOU agent's background tail, after its state word: ` · ⚙ N`
/// (` · ⚙` when the count is unknown). For a needs-input agent whose work
/// is still out (`work_out`: the library's `work.out`, the same fact as the
/// tab's gear). None otherwise.
pub fn bg_tail(cat: Option<Cat>, work_out: bool, count: Option<u32>) -> Option<String> {
    (cat == Some(Cat::NeedsInput) && work_out)
        .then(|| count.map_or_else(|| format!(" · {STRIP_GEAR}"), |n| format!(" · {STRIP_GEAR} {n}")))
}

/// Per-bucket counts (agent-roster.py `counts`, which returns the non-zero
/// ones in CATS order: see [`Counts::nonzero`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts(pub [usize; 6]);

impl Counts {
    /// Each window id once (a linked window is one agent).
    pub fn of<'a>(ws: impl IntoIterator<Item = &'a Window>) -> Counts {
        let mut seen = HashSet::new();
        let mut n = [0usize; 6];
        for w in ws {
            if let Some(c) = w.cat() {
                if seen.insert(w.id.as_str()) {
                    n[c as usize] += 1;
                }
            }
        }
        Counts(n)
    }

    pub fn get(&self, c: Cat) -> usize {
        self.0[c as usize]
    }

    pub fn total(&self) -> usize {
        self.0.iter().sum()
    }

    /// `[(cat, n)]` in CATS order, zero counts dropped (`✕1 ◉2 ◐4`).
    pub fn nonzero(&self) -> Vec<(Cat, usize)> {
        Cat::ALL.iter().filter(|&&c| self.get(c) > 0).map(|&c| (c, self.get(c))).collect()
    }
}

/// agent-roster.py `Roster.dot` colour: the live mark of a window, by its
/// `show` verdict. Failed red, needs-you yellow, done green; working pulses
/// pink/blue with @agent_blink, except the window the client is on, which
/// never pulses (blue); limited peach, paused violet (steady); idle overlay;
/// None for a plain shell.
pub fn dot_color(w: &Window, blink: bool, is_current: bool) -> Option<&'static str> {
    Some(match w.show() {
        ShowValue::Failed => "red",
        ShowValue::NeedsYou => "yellow",
        ShowValue::Done => "green",
        ShowValue::Working => {
            if is_current || !blink {
                "blue"
            } else {
                "pink"
            }
        }
        ShowValue::Limited => LIMIT_HUE,
        ShowValue::Paused => PAUSED_HUE,
        ShowValue::Idle => "overlay",
        ShowValue::None => return None,
    })
}

/// nf-md-cog / nf-md-mouse: the popup's workflow and cua icons (Nerd Font).
pub const GEAR: &str = "\u{F0493}";
pub const MOUSE: &str = "\u{F037D}";
/// The strip's text equivalents (no Nerd Font needed).
pub const STRIP_GEAR: &str = "⚙";
pub const STRIP_MOUSE: &str = "◎";

/// Which side flag a window wears, if any (workflow wins over cua).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    Workflow,
    Cua,
}

/// agent-roster.py `Roster.glyph` / `strip_glyph`: the flag and its colour,
/// the tab's glyph slot as the library decides it. Workflow (`work.out`: its
/// own background work, or busy children: one gear for both): teal/dimteal
/// with the pulse. Cua (`work.cua_live`: driving an app inside a live turn;
/// the 60 s linger after a turn ended drives nothing and shows nothing):
/// overlay while it needs you, else blue/dimblue with the pulse.
pub fn flag(w: &Window, blink: bool) -> Option<(Flag, &'static str)> {
    if w.state.is_empty() {
        return None;
    }
    if w.rec.work.out {
        Some((Flag::Workflow, if blink { "teal" } else { "dimteal" }))
    } else if w.rec.work.cua_live {
        Some((Flag::Cua, if w.attention() { "overlay" } else if blink { "blue" } else { "dimblue" }))
    } else {
        None
    }
}

/// agent-roster.py `KIND_GLYPH`.
pub fn kind_glyph(kind: &str) -> Option<&'static str> {
    match kind {
        "claude" => Some("✳"),
        "codex" => Some("⬢"),
        // nf-oct-terminal (U+F489): Nerd Font, one cell like the others.
        "opencode" => Some("\u{f489}"),
        // Grok Build: four-pointed star (U+2726), one cell.
        "grok" => Some("✦"),
        // GitHub Copilot CLI and Antigravity CLI: their AgentMarks logos
        // ([`HARNESSES`]' glyphs, one cell on their own).
        "copilot" => Some("\u{10C108}"),
        "agy" => Some("\u{10C118}"),
        _ => None,
    }
}

/// One harness's row of [`HARNESSES`]: its id (the `@agent_harness` /
/// `@agent_kind` value), its AgentMarks glyph (a plane-16 private-use code
/// point), its colour (a palette name, [`crate::palette`]) and its one-letter
/// stand-in for text dumps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HarnessRow {
    pub id: &'static str,
    pub glyph: char,
    pub hue: &'static str,
    pub initial: char,
}

const fn h(id: &'static str, glyph: char, hue: &'static str, initial: char) -> HarnessRow {
    HarnessRow { id, glyph, hue, initial }
}

/// EVERY harness the sidebar marks, ONE row each: a new harness is one line
/// here (its id, its AgentMarks code point, its colour, its initial). The
/// colours are brand-ish, from the palette, each holding 3:1 on every card
/// surface (the zebra, the client's lift, the NEEDS YOU tints) and never a
/// state's own hue (no `blue`, `yellow`, `green`, `red`, `violet`): Claude
/// orange, Codex near-white, opencode teal, Grok grey (`sub`), Abby a true
/// red (`h_abby`: apart from the failed state's pink-red); the rest grouped
/// by brand (the monochrome brands near-white, the blue ones `sky` /
/// `h_sapphire`, purple ones `mauve` / `lavender`, ...). Ids not yet set by
/// any hook are still listed: the mark is ready when one is. The LAST row is
/// OTHER, the mark of any id not listed (unset, `agent` included): faint
/// (`overlay1`).
pub const HARNESSES: [HarnessRow; 25] = [
    h("claude", '\u{10C100}', "h_claude", 'C'),
    h("codex", '\u{10C101}', "h_codex", 'X'),
    h("opencode", '\u{10C102}', "teal", 'O'),
    h("grok", '\u{10C103}', "sub", 'G'),
    h("abby", '\u{10C104}', "h_abby", 'A'),
    h("gemini", '\u{10C106}', "sky", 'E'),
    h("cursor", '\u{10C107}', "h_codex", 'U'),
    h("copilot", '\u{10C108}', "h_codex", 'P'),
    h("amp", '\u{10C109}', "pink", 'M'),
    h("cline", '\u{10C10A}', "h_codex", 'L'),
    h("roo", '\u{10C10B}', "mauve", 'R'),
    h("kilo", '\u{10C10C}', "h_gold", 'K'),
    h("goose", '\u{10C10D}', "h_codex", 'H'),
    h("qwen", '\u{10C10E}', "lavender", 'Q'),
    h("kimi", '\u{10C10F}', "sub", 'I'),
    h("warp", '\u{10C110}', "h_sapphire", 'W'),
    h("windsurf", '\u{10C111}', "teal", 'F'),
    h("droid", '\u{10C112}', "peach", 'D'),
    h("devin", '\u{10C113}', "sky", 'V'),
    h("auggie", '\u{10C114}', "h_flamingo", 'N'),
    h("vibe", '\u{10C115}', "h_claude", 'Y'),
    h("deepseek", '\u{10C116}', "h_sapphire", 'S'),
    h("ollama", '\u{10C117}', "h_codex", 'J'),
    // Google's Antigravity CLI (`@agent_kind agy`, its own hooks): the Google
    // blue of the blue brands, apart from gemini's `sky`.
    h("agy", '\u{10C118}', "h_sapphire", 'T'),
    h("other", '\u{10C105}', "overlay1", '?'),
];

/// Which HARNESS runs an agent: a row of [`HARNESSES`], what its sidebar
/// card's harness mark ([`Harness::mark`], [`Harness::hue`]) says, under its
/// letter. From the window's `@agent_harness` when set (a harness that runs
/// on another one's hooks says so there: `abby`, whose `@agent_kind` is
/// `claude`), else its `@agent_kind`; any id not in the table, unset
/// included, is [`Harness::OTHER`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Harness(usize);

impl std::fmt::Debug for Harness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Harness({})", self.name())
    }
}

impl Default for Harness {
    fn default() -> Harness {
        Harness::OTHER
    }
}

impl Harness {
    /// The mark of an id the table does not list: its last row.
    pub const OTHER: Harness = Harness(HARNESSES.len() - 1);

    /// The AgentMarks font's CONTINUATION code point: one cell, blank on
    /// its own; after a glyph it is part of that glyph's ligature.
    pub const CONTINUATION: char = '\u{10C1FF}';

    /// Every harness, in table order (OTHER last).
    pub fn all() -> impl Iterator<Item = Harness> {
        (0..HARNESSES.len()).map(Harness)
    }

    /// The harness with this id (trimmed, case-insensitive), else OTHER.
    pub fn named(id: &str) -> Harness {
        let id = id.trim();
        HARNESSES.iter().position(|r| r.id.eq_ignore_ascii_case(id)).map_or(Harness::OTHER, Harness)
    }

    /// `@agent_harness` (wins when non-empty) else `@agent_kind` → the
    /// harness ([`Harness::named`]): an unknown id in either place is OTHER.
    pub fn of(harness: &str, kind: &str) -> Harness {
        let h = harness.trim();
        Harness::named(if h.is_empty() { kind } else { h })
    }

    fn row(self) -> &'static HarnessRow {
        &HARNESSES[self.0]
    }

    /// Its id (`claude`, ..., `other`).
    pub fn name(self) -> &'static str {
        self.row().id
    }

    /// The harness's logo: ONE cell, a fixed code point of the AgentMarks
    /// font (plane-16 private use, U+10C100..; the table row's own code
    /// point, see the font's README; WezTerm's fallback font
    /// draws it at a one-cell advance, and [`crate::text::wez::dwidth`]
    /// counts it one).
    pub fn glyph(self) -> char {
        self.row().glyph
    }

    /// The 3-cell mark: the glyph and two [`Harness::CONTINUATION`]s, which
    /// WezTerm shapes (one run: same fg, bg and attributes) into ONE logo
    /// three cells wide and a full cell high. Three cells to
    /// [`crate::text::wez::dwidth`].
    pub fn mark(self) -> String {
        [self.glyph(), Self::CONTINUATION, Self::CONTINUATION].iter().collect()
    }

    /// The mark's colour, a palette name ([`HARNESSES`]).
    pub fn hue(self) -> &'static str {
        self.row().hue
    }

    /// A one-letter stand-in for the glyph where the font is not there (a
    /// text dump for people to read): C claude, X codex, O opencode, G grok,
    /// A abby, ? other.
    pub fn initial(self) -> char {
        self.row().initial
    }
}

/// agent-roster.py `DETAIL_WORD`: @agent_detail_kind as a word.
pub fn detail_word(kind: &str) -> Option<&'static str> {
    match kind {
        "perm" => Some("perm"),
        "ask" => Some("asks"),
        "fail" => Some("fail"),
        "done" => Some("done"),
        "run" => Some("run"),
        "limit" => Some("limit"),
        _ => None,
    }
}

/// agent-roster.py `STATE_WORDS` plus the popup's row words: the `show`
/// verdict in words. Limited says `limit`; a working agent whose own turn
/// ended while its work is still out (`turn.state` done, `work.out`: display
/// text only) `done · fleet out`.
pub fn state_words(w: &Window) -> &'static str {
    match w.show() {
        ShowValue::Failed => "failed",
        ShowValue::NeedsYou => "waiting on you",
        ShowValue::Working
            if w.rec.turn.state == agent_state::record::TurnState::Done && w.rec.work.out =>
        {
            "done · fleet out"
        }
        ShowValue::Working => "working",
        ShowValue::Limited => "limit",
        ShowValue::Paused => "paused",
        ShowValue::Done => "done",
        ShowValue::Idle => "idle",
        ShowValue::None => "",
    }
}

/// One NEEDS YOU entry: a window whose `returned` verdict holds (contract
/// section 3: tier 0 failed, 1 needs-you, loud or seen, 2 done and no
/// parent), at its record's place (`session`, `window_index`: a linked
/// window's first non-hidden row, the library's rule), with its stamp.
#[derive(Debug, Clone, PartialEq)]
pub struct Returned<'a> {
    pub window: &'a Window,
    /// The `returned` tier.
    pub tier: u8,
    /// The state stamp the order went by: the window's `since_t` (after
    /// [`crate::stamps`] laid a restored tab's stored stamp over it), as
    /// digits, else [`NO_STAMP`].
    pub stamp: String,
}

/// NEEDS YOU in the library's `returned` order (`agent-status returned`,
/// which `agent-jump.sh list` prints): every window id once with a non-null
/// `returned` verdict, sessions in agent-jump's `EXCLUDE` dropped
/// (`agent_state::publish::excluded`), sorted by tier, then `since` (missing
/// last), then session (bytes) and window index. The only input agent-ui
/// adds is `since`: it sorts by [`Window::since_t`], so a stamp
/// [`crate::stamps`] restored is the one sorted by.
pub fn returned(windows: &[Window]) -> Vec<Returned<'_>> {
    let mut seen = HashSet::new();
    let mut v: Vec<Returned<'_>> = Vec::new();
    for w in windows {
        if w.state.is_empty() || !seen.insert(w.id.as_str()) {
            continue;
        }
        let Some(tier) = w.rec.v.returned.value else { continue };
        let (session, index) = (w.rec.session.as_str(), w.rec.window_index);
        if agent_state::publish::excluded(session) {
            continue;
        }
        // (The record's own row: the place a jump lands.)
        let row = windows.iter().find(|r| r.id == w.id && r.session == session && i64::from(r.index) == index).unwrap_or(w);
        let stamp = row.since_t.map_or_else(|| NO_STAMP.to_string(), |t| t.to_string());
        v.push(Returned { window: row, tier, stamp });
    }
    let key = |r: &Returned| {
        (r.tier, r.window.since_t.unwrap_or(agent_state::publish::MISSING_SINCE), r.window.session.clone(), r.window.index)
    };
    v.sort_by_key(key);
    v
}

impl Returned<'_> {
    /// Its line of `agent-jump.sh list` (LIST FORMAT v1, what that script
    /// prints from `agent-status returned`): `win\tsession\tindex\tstate\t
    /// stamp\tlabel`. The label is the library's (summary, else the window
    /// name); a delegated child's (its family root is another window) is
    /// its ROOT's, read as the script reads it (`list-windows` lines: the
    /// summary's first line, else the name's), its own when the root is
    /// gone. Tabs, newlines and returns in the label read as spaces.
    pub fn list_line(&self, windows: &[Window]) -> String {
        let w = self.window;
        let root = w.rec.family.root.as_str();
        let own = || w.rec.label.clone();
        let label = if !root.is_empty() && root != w.id {
            windows.iter().find(|r| r.id == root).map_or_else(own, |r| {
                let l = if r.summary.is_empty() { &r.name } else { &r.summary };
                l.split('\n').next().unwrap_or("").to_string()
            })
        } else {
            own()
        };
        let label = label.replace(['\t', '\n', '\r'], " ");
        format!("{}\t{}\t{}\t{}\t{}\t{label}", w.id, w.session, w.index, w.state, self.stamp)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmux::tests::row;
    use crate::tmux::Window;

    /// `@agent_harness` beats `@agent_kind` (abby runs on claude's hooks);
    /// each kind maps to its own; empty, unknown and junk are `Other`.
    #[test]
    fn harness_parses() {
        let n = Harness::named;
        assert_eq!(Harness::of("abby", "claude"), n("abby"));
        assert_eq!(Harness::of(" Abby ", ""), n("abby"));
        assert_eq!(Harness::of("", "claude").name(), "claude");
        assert_eq!(Harness::of("  ", "codex").name(), "codex");
        assert_eq!(Harness::of("", "opencode").name(), "opencode");
        assert_eq!(Harness::of("", "grok").name(), "grok");
        // The two hook kinds that are their own harness (no @agent_harness).
        assert_eq!(Harness::of("", "copilot").name(), "copilot");
        assert_eq!(Harness::of("", "agy").name(), "agy");
        assert_ne!(Harness::of("", "agy"), Harness::of("", "gemini"));
        assert_eq!(Harness::of("", ""), Harness::OTHER);
        assert_eq!(Harness::of("", "vim"), Harness::OTHER);
        // A harness the sidebar does not know is no claude, whatever the kind.
        assert_eq!(Harness::of("nanocoder", "claude"), Harness::OTHER);
        assert_eq!(Harness::default(), Harness::OTHER);
        assert_eq!(Harness::OTHER.name(), "other");
        assert_eq!(format!("{:?}", n("abby")), "Harness(abby)");
        // The table: ids, glyphs and initials unique; every glyph one cell
        // of the AgentMarks block (never the continuation); every colour a
        // palette name; OTHER last.
        let ids: std::collections::BTreeSet<_> = HARNESSES.iter().map(|r| r.id).collect();
        let glyphs: std::collections::BTreeSet<_> = HARNESSES.iter().map(|r| r.glyph).collect();
        let inits: std::collections::BTreeSet<_> = HARNESSES.iter().map(|r| r.initial).collect();
        assert!(ids.len() == HARNESSES.len() && glyphs.len() == HARNESSES.len() && inits.len() == HARNESSES.len());
        assert_eq!(Harness::all().count(), HARNESSES.len());
        assert_eq!(Harness::all().last(), Some(Harness::OTHER));
        for h in Harness::all() {
            assert!(crate::text::wez::AGENT_MARKS.contains(&(h.glyph() as u32)) && h.glyph() != Harness::CONTINUATION, "{h:?}");
            assert_eq!(crate::text::wez::char_width(h.glyph()), 1, "{h:?}");
            assert_eq!(crate::text::wez::dwidth(&format!(" {} ", h.glyph())), 3, "{h:?}");
            // The ligature form: three cells, three clusters of one each.
            assert_eq!(crate::text::wez::dwidth(&h.mark()), 3, "{h:?}");
            assert_eq!(crate::text::wez::clusters(&h.mark()).iter().map(|c| c.1).collect::<Vec<_>>(), [1, 1, 1], "{h:?}");
            assert_eq!(Harness::named(h.name()), h);
            crate::palette::hex(h.hue());
        }
        // Today's fixed code points (the font's contract).
        let mut fixed: Vec<(u32, &str)> = Harness::all().map(|h| (h.glyph() as u32, h.name())).collect();
        fixed.sort();
        let font = ["claude", "codex", "opencode", "grok", "abby", "other", "gemini", "cursor", "copilot", "amp", "cline",
            "roo", "kilo", "goose", "qwen", "kimi", "warp", "windsurf", "droid", "devin", "auggie", "vibe", "deepseek", "ollama",
            "agy"];
        let want: Vec<(u32, &str)> = font.iter().enumerate().map(|(k, id)| (0x10C100 + k as u32, *id)).collect();
        assert_eq!(fixed, want);
        // `agent` (a generic kind) is no harness of its own.
        assert_eq!(n("agent"), Harness::OTHER);
        assert_eq!(n(" Gemini "), Harness::of("", "gemini"));
        // No harness wears a STATE's own colour.
        for h in Harness::all() {
            assert!(!["blue", "yellow", "green", "red", "violet", "dimblue", "dimteal"].contains(&h.hue()), "{h:?}");
        }
        assert_eq!(n("abby").initial(), 'A');
        assert_eq!(Harness::CONTINUATION as u32, 0x10C1FF);
        assert_eq!(crate::text::wez::char_width(Harness::CONTINUATION), 1);
        assert!(crate::text::wez::AGENT_MARKS.contains(&0x10C1FF));
        assert_eq!(n("codex").mark(), "\u{10C101}\u{10C1FF}\u{10C1FF}");
    }

    /// The menu's one-cell kind glyph (agent-roster.py `KIND_GLYPH`): copilot
    /// and agy wear their harness logo, one cell; an unknown kind has none.
    #[test]
    fn kind_glyphs() {
        for k in ["copilot", "agy"] {
            let g = kind_glyph(k).unwrap();
            assert_eq!(g.chars().collect::<Vec<_>>(), [Harness::named(k).glyph()], "{k}");
            assert_eq!(crate::text::wez::dwidth(g), 1, "{k}");
        }
        for k in ["claude", "codex", "opencode", "grok"] {
            assert_eq!(crate::text::wez::dwidth(kind_glyph(k).unwrap()), 1, "{k}");
        }
        assert_eq!((kind_glyph(""), kind_glyph("gemini")), (None, None));
    }

    fn w(set: &[(&str, &str)]) -> Window {
        Window::parse(&row("s", 1, "@1", set)).unwrap()
    }

    /// `windows` derived together, as a snapshot is (families, kid counts).
    fn derived(mut ws: Vec<Window>) -> Vec<Window> {
        crate::status::derive(&mut ws, &[], &Default::default(), crate::status::now());
        ws
    }

    /// ASKS WHILE WORK IS OUT: an agent waiting on Mack lands in NEEDS YOU
    /// (and its count, and its colour) whatever still runs beside it - a
    /// workflow, a cua session, a raised ask's background work: the
    /// library's `show` precedence.
    #[test]
    fn needs_input_and_failed_win_over_in_flight() {
        let st = |state: &str, set: &[(&str, &str)]| {
            let mut v = vec![("state", state)];
            v.extend_from_slice(set);
            w(&v)
        };
        for flags in [&[("workflow", "1")][..], &[("cua", "1")], &[("workflow", "1"), ("ask_bg", "1")]] {
            let ask = st("needs-input", flags);
            assert_eq!(ask.cat(), Some(Cat::NeedsInput), "{flags:?}");
            assert_eq!((Cat::rank(ask.cat()), dot_color(&ask, true, false)), (1, Some("yellow")), "{flags:?}");
            let fail = st("failed", flags);
            assert_eq!(fail.cat(), Some(Cat::Failed), "{flags:?}");
        }
        // Still: running with a gear is working, done with one is working
        // (not returned).
        assert_eq!(st("running", &[("workflow", "1")]).cat(), Some(Cat::Working));
        let held = st("done", &[("workflow", "1")]);
        assert_eq!((held.cat(), held.rec.v.returned.value), (Some(Cat::Working), None));
        let c = Counts::of([&st("needs-input", &[("workflow", "1"), ("ask_bg", "1")])]);
        assert_eq!(c.nonzero(), vec![(Cat::NeedsInput, 1)]);
    }

    #[test]
    fn ask_bg_count_and_the_needs_you_tail() {
        assert_eq!(ask_bg_count("1"), None);
        assert_eq!(ask_bg_count("1 3"), Some(3));
        for junk in ["", "1 x", "1 0", "1 -2", " "] {
            assert_eq!(ask_bg_count(junk), None, "{junk:?}");
        }
        let ask = Some(Cat::NeedsInput);
        assert_eq!(bg_tail(ask, true, None).as_deref(), Some(" · ⚙"));
        assert_eq!(bg_tail(ask, true, Some(3)).as_deref(), Some(" · ⚙ 3"));
        assert_eq!(bg_tail(ask, false, Some(3)), None);
        assert_eq!(bg_tail(Some(Cat::Failed), true, None), None);
        assert_eq!(bg_tail(Some(Cat::Working), true, None), None);
    }

    fn win(session: &str, index: u32, id: &str, state: &str, since: Option<&str>, workflow: &str) -> Window {
        let mut set = vec![("state", state), ("workflow", workflow)];
        // The hidden sessions carry @space_hidden, as live (it decides a
        // linked window's place).
        if ["agents", "stash", "scratch", "btop-popup"].contains(&session) {
            set.push(("space_hidden", "1"));
        }
        if let Some(s) = since {
            set.push(("since", s));
        }
        Window::parse(&row(session, index, id, &set)).unwrap()
    }

    /// The old NEEDS_FIXTURE: every rule of the queue. Linked windows are
    /// extra rows with the same id.
    pub fn needs_fixture() -> Vec<Window> {
        let mut v = vec![
            win("main", 1, "@1", "done", Some("300 done"), ""),
            win("main", 2, "@2", "needs-input", Some("200 needs-input"), ""),
            win("work", 1, "@3", "failed", Some("400 failed"), ""),
            win("work", 2, "@4", "done", Some("50 done"), "1"),
            win("work", 3, "@5", "running", Some("10 running"), ""),
            win("work", 4, "@6", "", None, ""),
            win("main", 3, "@7", "needs-input", None, ""),
            win("main", 4, "@8", "needs-input", Some(""), ""),
            win("main", 5, "@9", "needs-input", Some("abc"), ""),
            win("main", 6, "@10", "needs-input", Some("12a needs-input"), ""),
            win("main", 7, "@11", "needs-input", Some("  150 needs-input"), ""),
            win("main", 8, "@12", "needs-input", Some("0150\tneeds-input"), ""),
            win("main", 9, "@13", "failed", Some("99999999999 failed"), ""),
            win("main", 10, "@14", "done", Some("300 done"), "0"),
            win("agents", 1, "@20", "failed", Some("1 failed"), ""),
            win("stash", 1, "@22", "failed", Some("1 failed"), ""),
            win("scratch", 1, "@23", "failed", Some("1 failed"), ""),
            win("btop-popup", 1, "@24", "failed", Some("1 failed"), ""),
            win("agents stash", 1, "@25", "failed", Some("1 failed"), ""),
            win("stash2", 1, "@26", "failed", Some("1 failed"), ""),
            win("B", 1, "@30", "done", Some("500 done"), ""),
            win("a", 1, "@31", "done", Some("500 done"), ""),
            win("a", 10, "@39", "done", Some("500 done"), ""),
            win("a", 2, "@40", "done", Some("500 done"), ""),
            win("Ω", 9, "@71", "needs-input", None, ""),
            win("Ω", 7, "@72", "needs-input", None, ""),
            win("日本", 4, "@73", "needs-input", None, ""),
            win("zz", 1, "@50", "failed", Some("5 failed"), ""),
            win("stash", 2, "@51", "failed", Some("6 failed"), ""),
        ];
        // links: @50 also in main and stash; @51 also in yy
        for s in ["main", "stash"] {
            v.push(win(s, 50, "@50", "failed", Some("5 failed"), ""));
        }
        v.push(win("yy", 51, "@51", "failed", Some("6 failed"), ""));
        derived(v)
    }

    fn ids<'a>(rows: &'a [Returned<'a>]) -> Vec<&'a str> {
        rows.iter().map(|r| r.window.id.as_str()).collect()
    }

    /// NEEDS YOU is the library's `returned`: by tier, then the stamp
    /// (missing last), then session bytes and window index; EXCLUDE dropped;
    /// a linked window once, at its record's row.
    #[test]
    fn returned_is_the_library_order() {
        let ws = needs_fixture();
        let got = returned(&ws);
        let g = ids(&got);
        assert_eq!(&g[..3], ["@26", "@50", "@51"]); // failed, oldest first; linked rows once
        for wid in ["@4", "@14", "@5", "@6", "@20", "@22", "@23", "@24", "@25"] {
            assert!(!g.contains(&wid), "{wid} queued");
        }
        let pos = |id: &str| g.iter().position(|x| *x == id).unwrap();
        assert!(pos("@40") < pos("@39")); // a:2 before a:10
        assert!(pos("@11") < pos("@12")); // both 150: main:7 before main:8
        assert!(pos("@12") < pos("@2")); // "0150" is 150, before 200
        assert!(pos("@9") < pos("@1")); // no stamp: last of its tier, not of all
        assert!(pos("@13") > pos("@3")); // 99999999999 is a real stamp, and bigger than 400
        assert!(pos("@30") < pos("@31")); // session bytes: B before a, whatever the locale
        assert!(pos("@72") < pos("@71") && pos("@71") < pos("@73")); // Ω:7, Ω:9, then 日本
        // The kept row of a linked window is its record's: its first row
        // whose session is not @space_hidden (zz:1, the first; yy for @51,
        // whose first row is in the hidden stash).
        let r = |id: &str| got.iter().find(|r| r.window.id == id).unwrap();
        assert_eq!((r("@50").window.session.as_str(), r("@51").window.session.as_str()), ("zz", "yy"));
        // The stamp is the parsed epoch (the library's reading).
        assert_eq!((r("@12").stamp.as_str(), r("@11").stamp.as_str(), r("@7").stamp.as_str()), ("150", "150", NO_STAMP));
        assert_eq!((r("@3").tier, r("@2").tier, r("@1").tier), (0, 1, 2));
    }

    #[test]
    fn predicates() {
        let w = |state: &str, wf: &str, cua: &str| w(&[("state", state), ("workflow", wf), ("cua", cua)]);
        assert!(w("failed", "", "").attention() && w("needs-input", "1", "").attention());
        assert!(!w("done", "1", "").attention() && w("done", "", "").attention());
        assert_eq!(w("done", "1", "").cat(), Some(Cat::Working)); // done with a fleet out: working
        assert_eq!(w("idle", "", "").cat(), Some(Cat::Idle));
        assert_eq!(w("", "", "").cat(), None);
        // A flag alone (no @agent_state) is a shell, not an agent.
        assert_eq!(w("", "1", "").cat(), None);
        assert_eq!(Cat::rank(w("", "", "").cat()), 9);
        // Unknown state: idle, never needs.
        assert_eq!((w("weird", "", "").cat(), w("weird", "", "").attention()), (Some(Cat::Idle), false));
        assert_eq!(dot_color(&w("running", "", ""), true, false), Some("pink"));
        assert_eq!(dot_color(&w("running", "", ""), false, false), Some("blue"));
        assert_eq!(dot_color(&w("running", "", ""), true, true), Some("blue")); // never pulses under you
        assert_eq!(dot_color(&w("idle", "", ""), true, false), Some("overlay"));
        assert_eq!(dot_color(&w("", "", ""), true, false), None);
        assert_eq!(flag(&w("running", "1", "1"), true), Some((Flag::Workflow, "teal")));
        assert_eq!(flag(&w("needs-input", "", "1"), true), Some((Flag::Cua, "overlay")));
        assert_eq!(flag(&w("running", "", "1"), false), Some((Flag::Cua, "dimblue")));
        assert_eq!(state_words(&w("done", "1", "")), "done · fleet out");
        for (s, c) in [("failed", Cat::Failed), ("needs-input", Cat::NeedsInput), ("done", Cat::Done)] {
            assert_eq!(dot_color(&w(s, "", ""), true, false), Some(c.hue()));
        }
    }

    /// Contract 3.1: a cua flag left after the turn ended drives nothing:
    /// not working, no mouse flag (it was working before, by the raw flag).
    #[test]
    fn a_cua_tail_after_the_turn_is_not_working() {
        for state in ["done", "idle"] {
            let t = w(&[("state", state), ("cua", "Safari")]);
            assert!(t.rec.work.cua_tail && !t.working(), "{state}");
            assert_ne!(t.cat(), Some(Cat::Working), "{state}");
            assert_eq!(flag(&t, true), None, "{state}");
        }
        // During the turn it is live: working, the mouse.
        let live = w(&[("state", "running"), ("cua", "Safari")]);
        assert!(live.working() && live.rec.work.cua_live);
        assert_eq!(flag(&live, false), Some((Flag::Cua, "dimblue")));
    }

    /// A held turn (Stop held for work: running, its turn closed, a gear):
    /// working, its own turn done.
    #[test]
    fn a_held_turn_is_working() {
        let h = w(&[("state", "running"), ("turn_end", "300 - loud"), ("workflow", "wf")]);
        assert!(h.rec.work.held && !h.rec.turn.open);
        assert_eq!((h.cat(), h.working(), h.rec.v.returned.value), (Some(Cat::Working), true, None));
        assert_eq!(state_words(&h), "done · fleet out");
    }

    /// Contract 3.1: a question Mack has SEEN but not answered stays in
    /// NEEDS YOU (tier 1), quiet (not loud); unseen it is loud.
    #[test]
    fn a_seen_question_stays_needs_you_quiet() {
        let seen = w(&[("state", "needs-input"), ("detail_kind", "ask"), ("since", "900 needs-input"), ("seen_at", "950")]);
        assert_eq!((seen.cat(), seen.loud(), seen.rec.v.returned.value), (Some(Cat::NeedsInput), false, Some(1)));
        assert_eq!(returned(std::slice::from_ref(&seen)).len(), 1);
        let fresh = w(&[("state", "needs-input"), ("detail_kind", "ask"), ("since", "900 needs-input"), ("seen_at", "899")]);
        assert_eq!((fresh.cat(), fresh.loud()), (Some(Cat::NeedsInput), true));
    }

    /// A finish Mack has seen (idle with its done message) is idle: no
    /// "recently done" window of its own (the old 10-minute ✓ done).
    #[test]
    fn a_seen_finish_is_idle() {
        let now = agent_state::clock::now_secs().to_string();
        let v = w(&[("state", "idle"), ("detail_kind", "done"), ("detail", "shipped it"), ("since", &format!("{now} idle"))]);
        assert_eq!((v.cat(), v.attention(), v.rec.v.returned.value), (Some(Cat::Idle), false, None));
    }

    /// Paused (docs/agent-pause.md "The paused state"): its own bucket, ⏸
    /// violet, ranked with the quiet states, never attention, never in
    /// NEEDS YOU, never done-green: `paused` as written, and done / idle
    /// with `@agent_paused` set (contract 3.1 (a): the flag wins over a
    /// done turn). Running or asking with the flag keeps its live state.
    #[test]
    fn paused_is_its_own_quiet_state() {
        let w = |state: &str, flag: &str, wf: &str| w(&[("state", state), ("paused", flag), ("workflow", wf), ("since", "5 x")]);
        for (state, flag) in [("paused", ""), ("done", "1792418628"), ("idle", "1792418628"), ("paused", "1792418628")] {
            let p = w(state, flag, "");
            let ctx = format!("{state} + {flag:?}");
            assert_eq!(p.state, "paused", "{ctx}");
            assert_eq!(p.cat(), Some(Cat::Paused), "{ctx}");
            assert!(!p.attention() && !p.working(), "{ctx}");
            assert_eq!(Cat::rank(p.cat()), 4, "{ctx}");
            assert_eq!(dot_color(&p, true, false), Some("violet"), "{ctx}");
            assert_eq!(dot_color(&p, false, true), Some("violet"), "{ctx}"); // steady: no pulse
            assert_eq!(state_words(&p), "paused", "{ctx}");
            assert!(returned(std::slice::from_ref(&p)).is_empty(), "{ctx}");
        }
        // Still running / asking with the flag: its live state, as before.
        let r = w("running", "1792418628", "");
        assert_eq!((r.cat(), dot_color(&r, true, false)), (Some(Cat::Working), Some("pink")));
        let n = w("needs-input", "1792418628", "");
        assert_eq!(n.cat(), Some(Cat::NeedsInput));
        assert_eq!(returned(std::slice::from_ref(&n)).len(), 1);
        assert_eq!((Cat::Paused.glyph(), Cat::Paused.hue(), Cat::Paused.name()), ("⏸", "violet", "paused"));
        assert_eq!(crate::palette::hex(PAUSED_HUE), "#7f6bff");
        assert_eq!(Cat::of_state("paused"), Some(Cat::Paused));
        // The bucket order: after working, before idle.
        assert_eq!(Cat::ALL, [Cat::Failed, Cat::NeedsInput, Cat::Done, Cat::Working, Cat::Paused, Cat::Idle]);
        let ws: Vec<Window> = vec![w("paused", "", ""), w("done", "9", ""), w("idle", "", "")]
            .into_iter()
            .enumerate()
            .map(|(i, mut x)| {
                x.id = format!("@{i}");
                x
            })
            .collect();
        assert_eq!(Counts::of(&ws).nonzero(), vec![(Cat::Paused, 2), (Cat::Idle, 1)]);
    }

    /// Rate-limited (docs/agent-roster.md "Rate-limited agents"): `show`
    /// limited. Out of NEEDS YOU, rank 4, never attention, the limit mark
    /// in peach, `limit`; running again it is working, not limited.
    #[test]
    fn limited_is_paused_with_a_reason() {
        let l = "1792420000 five_hour 1792410000";
        let w = |state: &str, flag: &str, limit: &str, wf: &str| {
            w(&[("state", state), ("paused", flag), ("limit", limit), ("workflow", wf), ("since", "5 x")])
        };
        for (state, flag) in [("paused", "1792410000"), ("paused", ""), ("idle", "1792410000"), ("idle", "")] {
            let p = w(state, flag, l, "");
            let ctx = format!("{state} + {flag:?}");
            assert!(p.limited(), "{ctx}: {:?}", p.rec.v.show);
            assert_eq!((p.cat(), Cat::rank(p.cat()), p.attention(), p.working()), (Some(Cat::Paused), 4, false, false), "{ctx}");
            assert_eq!((dot_color(&p, true, false), dot_color(&p, false, true)), (Some("peach"), Some("peach")), "{ctx}");
            assert_eq!(state_words(&p), "limit", "{ctx}");
            assert!(returned(std::slice::from_ref(&p)).is_empty(), "{ctx}");
        }
        // Done with the limit's own flag (contract case 23: the limit's flag
        // is no pause flag): its turn is done.
        assert_eq!(w("done", "1792410000", l, "").cat(), Some(Cat::Done));
        // Prompted again: not limited.
        let r = w("running", "", l, "");
        assert!(!r.limited());
        assert_eq!((r.cat(), state_words(&r), dot_color(&r, true, false)), (Some(Cat::Working), "working", Some("pink")));
        // A failed or asking agent with a stale limit is still what it is.
        assert!(!w("failed", "", l, "").limited() && !w("needs-input", "", l, "").limited());
        // No limit: plain paused.
        let p = w("paused", "1", "", "");
        assert!(!p.limited());
        assert_eq!((dot_color(&p, true, false), state_words(&p)), (Some("violet"), "paused"));
        // The mark and its colour (they must match the tab and CuaNotch).
        assert_eq!((LIMIT_GLYPH, LIMIT_HUE), ("\u{F13AB}", "peach"));
        assert_eq!(crate::palette::hex(LIMIT_HUE), "#fab387");
        assert_eq!(detail_word("limit"), Some("limit"));
    }

    /// `@agent_limit` parsed, and when a manual resume is allowed.
    #[test]
    fn limit_parse_and_resumable() {
        assert_eq!(Limit::parse("", ""), None);
        assert_eq!(Limit::parse("  ", "5"), None);
        let l = Limit::parse("1000 seven_day 900", "").unwrap();
        assert_eq!((l.resets_at, l.kind.as_str(), l.since, l.lifted), (1000, "seven_day", Some(900), None));
        assert!(!l.garbled && l.reset_at(1000.0) == Some(1000));
        // The stages around the reset.
        assert_eq!([999.0, 1000.0, 1119.0, 1120.0].map(|t| l.stage(t)),
            [Stage::Resets(1000), Stage::Resetting, Stage::Resetting, Stage::Passed]);
        assert_eq!(LIMIT_GRACE, 120);
        // agent-pause.py's rule: eligible from resets_at + its 120 s grace.
        assert!(!l.resumable(999.0) && !l.resumable(1000.0) && !l.resumable(1119.0));
        assert!(l.resumable(1120.0) && l.resumable(5000.0));
        // A reset that overflows, or one absurdly far: unknown, resumable.
        assert!(Limit::parse("99999999999999999999 five_hour 900", "").unwrap().resumable(1000.0));
        assert!(Limit::parse(&format!("{} five_hour 900", 1_000 + 401 * 86_400), "").unwrap().resumable(1000.0));
        assert!(!Limit::parse(&format!("{} five_hour 900", 1_000 + 399 * 86_400), "").unwrap().resumable(1000.0));
        let lifted = Limit::parse("1000 five_hour 900", "950").unwrap();
        assert!(lifted.resumable(10.0));
        assert_eq!(lifted.stage(10.0), Stage::Lifted);
        // Written 0: no reset time, resumable.
        let m = Limit::parse("0 model 900", "").unwrap();
        assert!(!m.garbled && m.stage(0.0) == Stage::NoTime && m.resumable(0.0));
        assert_eq!(Limit::parse("0 codex 900", "").unwrap().stage(5.0), Stage::NoTime);
        // Junk, a sign, an overflow: garbled, unknown. Absurdly far: unknown.
        for raw in ["x", "-5 model", "99999999999999999999 five_hour 1"] {
            let j = Limit::parse(raw, "").unwrap();
            assert!(j.garbled && j.resets_at == 0 && j.stage(1000.0) == Stage::Unknown && j.resumable(1000.0), "{raw}");
        }
        let j = Limit::parse("x", "").unwrap();
        assert_eq!((j.kind.as_str(), j.since), ("", None));
        let far = Limit::parse(&format!("{} seven_day 1", 1000 + LIMIT_HORIZON + 1), "").unwrap();
        assert_eq!((far.garbled, far.reset_at(1000.0), far.stage(1000.0)), (false, None, Stage::Unknown));
        let past = Limit::parse(&format!("{} seven_day 1", 1), "").unwrap();
        assert_eq!(past.stage(1.0 + LIMIT_HORIZON as f64 + 1.0), Stage::Unknown);
    }

    /// A PARENT with children working is in flight like one with a
    /// workflow out: working, the gear, a done turn not attention ("fleet
    /// out"); the kid counts are the library's (`kids.running`). With every
    /// child paused, the parent's pause shows (contract 3.1): paused.
    #[test]
    fn working_kids_are_the_parents_fleet() {
        let fam = |state: &str, kid: &str, extra: &[(&str, &str)]| {
            let mut p = vec![("state", state)];
            p.extend_from_slice(extra);
            derived(vec![
                Window::parse(&row("s", 1, "@1", &p)).unwrap(),
                Window::parse(&row("s", 2, "@2", &[("state", kid), ("child", "@1")])).unwrap(),
                Window::parse(&row("s", 3, "@3", &[("state", kid), ("child", "@1")])).unwrap(),
            ])
        };
        for state in ["idle", "done", "running"] {
            let ws = fam(state, "running", &[]);
            let p = &ws[0];
            assert_eq!((kids_running(p), p.working(), p.cat(), Cat::rank(p.cat())), (2, true, Some(Cat::Working), 3), "{state}");
            assert_eq!(p.kids, Some(Kids { total: 2, running: 2 }), "{state}");
            assert_eq!(flag(p, true), Some((Flag::Workflow, "teal")), "{state}");
            assert!(!p.attention(), "{state}");
        }
        assert_eq!(state_words(&fam("done", "running", &[])[0]), "done · fleet out");
        // Asking still wins.
        assert_eq!(fam("needs-input", "running", &[])[0].cat(), Some(Cat::NeedsInput));
        // No child working: its own state.
        for kid in ["idle", "done"] {
            let ws = fam("done", kid, &[]);
            assert_eq!((ws[0].cat(), ws[0].attention(), kids_running(&ws[0])), (Some(Cat::Done), true, 0), "{kid}");
        }
        // Every child paused, the parent's own turn done: paused (contract
        // 3.1; it used to read done, or working by the watcher's kid count).
        let ws = fam("done", "paused", &[]);
        assert_eq!((ws[0].cat(), ws[0].working(), kids_running(&ws[0])), (Some(Cat::Paused), false, 0));
        assert_eq!(ws[0].kids.map(|k| k.total), Some(2));
    }

    /// NEEDS YOU's kids rules, now the library's: a child that asks itself
    /// (failed or needs-you) is returned under its own id and place with
    /// its ROOT's label in `list`; a child's done is its parent's to report
    /// (never returned); a parent asking itself keeps its own row; a child
    /// in an excluded session is nothing.
    #[test]
    fn returned_lists_asking_kids() {
        let w = |s: &str, i: u32, id: &str, set: &[(&str, &str)]| Window::parse(&row(s, i, id, set)).unwrap();
        let ws = derived(vec![
            w("main", 1, "@1", &[("state", "idle"), ("summary", "Parent")]),
            w("work", 7, "@3", &[("state", "needs-input"), ("since", "120 needs-input"), ("child", "@1"), ("summary", "Kid")]),
            w("main", 2, "@4", &[("state", "needs-input"), ("since", "50 x"), ("summary", "Asker")]),
            w("main", 5, "@5", &[("state", "running"), ("child", "@4")]),
            w("main", 6, "@6", &[("state", "failed"), ("child", "junk")]),
            w("stash", 1, "@7", &[("state", "idle"), ("summary", "Hidden parent")]),
            w("main", 8, "@8", &[("state", "needs-input"), ("child", "@7")]),
            w("main", 9, "@9", &[("state", "needs-input"), ("child", "@4")]),
            w("stash", 2, "@10", &[("state", "needs-input"), ("child", "@1")]),
            w("main", 11, "@11", &[("state", "done"), ("child", "@1")]),
        ]);
        let got: Vec<String> = returned(&ws).iter().map(|r| r.list_line(&ws)).collect();
        assert_eq!(got, [
            "@6\tmain\t6\tfailed\t9999999999\tzsh",
            "@4\tmain\t2\tneeds-input\t50\tAsker",
            "@3\twork\t7\tneeds-input\t120\tParent",
            "@8\tmain\t8\tneeds-input\t9999999999\tHidden parent",
            "@9\tmain\t9\tneeds-input\t9999999999\tAsker",
        ]);
    }

    #[test]
    fn counting() {
        let ws: Vec<Window> = [("@1", "failed"), ("@2", "idle"), ("@2", "idle"), ("@3", ""), ("@4", "running")]
            .iter()
            .map(|(id, st)| Window::parse(&row("s", 1, id, &[("state", st)])).unwrap())
            .collect();
        let c = Counts::of(&ws);
        assert_eq!(c.nonzero(), vec![(Cat::Failed, 1), (Cat::Working, 1), (Cat::Idle, 1)]);
        assert_eq!(c.total(), 3);
    }

    /// Free text in a label is one line in `list`: tabs, newlines and
    /// returns read as spaces (the library's `cell`).
    #[test]
    fn list_labels_are_one_line() {
        let ws = derived(vec![
            Window::parse(&row("main", 1, "@1", &[("state", "failed"), ("since", "5 x"), ("summary", "a\nb\tc")])).unwrap(),
        ]);
        let got: Vec<String> = returned(&ws).iter().map(|r| r.list_line(&ws)).collect();
        assert_eq!(got, ["@1\tmain\t1\tfailed\t5\ta b c"]);
    }
}
