//! `agent-ui answer WINDOW_ID allow|deny [--client <tty>]`: answer an
//! agent's tool-permission prompt without going to its tab. The sidebar's
//! `y allow` / `n deny` chips on a NEEDS YOU card and the menu's Space y /
//! Space n run the same [`answer`].
//!
//! Nothing is typed on a guess. The window must be a Claude agent whose last
//! event was a permission gate (`@agent_kind` claude, `@agent_detail_kind`
//! perm), and its pane (the agent's own, [`Actions::agent_pane`]) must show
//! Claude Code's permission dialog RIGHT NOW: one `capture-pane -p` of the
//! visible screen, read by [`detect`]. A prompt already answered, an
//! AskUserQuestion, or a layout this does not know is refused, and nothing
//! is sent. The dialog as Claude Code 2.1.306 draws it (captured live):
//!
//! ```text
//!  Do you want to proceed?            (or "Do you want to create x.txt?", …)
//!  ❯ 1. Yes
//!    2. Yes, and always allow access to … from this project
//!    3. No
//!
//!  Esc to cancel · Tab to amend
//! ```
//!
//! Newer builds write the footer `tab to amend · … · esc to cancel` and
//! close the dialog with a rule carrying the session's title; a side panel
//! may be drawn right of it all. The rule the dialog starts with must be on
//! screen too: one taller than its pane is refused ([`Refusal::OffScreen`]).
//!
//! - allow: the digit of the option that reads exactly `Yes` (the single-use
//!   yes, never "Yes, and don't ask again"), which Claude's select takes as
//!   a pick on its own (no ⏎).
//! - deny: Esc, the dialog's own cancel (the `No` option's).
//!
//! Both only while the select's `❯` is on that `Yes` line: moved onto an
//! editable row ("Yes, and don't ask again for: …"), a digit would type
//! into it.
//!
//! Which prompt: a click or key names the prompt it saw ([`prompt_key`]:
//! the window's `@agent_since` and detail as drawn). A window whose current
//! prompt is another one (answered, then asked again) is refused, so a
//! stale frame can never answer the NEXT prompt.
//!
//! Check and send are one step: the capture rides in the same tmux call as
//! the pane's `cursor_y`, `history_size`, `pane_in_mode`, `pane_mode` and
//! `synchronize-panes` ([`STATE_FMT`]), and the keys go through ONE
//! `if-shell -F` whose condition is those same values ([`plan`]): a pane
//! that redrew or scrolled in between gets nothing. Keys go to the pane by
//! id (`send-keys -t %N`), never `session:index`. A pane left in copy mode
//! (or view mode: scrolled back, nobody there) captures its live screen but
//! would take the keys as copy-mode commands, so the same command list
//! cancels the mode first (only the scroll position is lost); any other
//! pane mode, and a window with `synchronize-panes` on (the keys would go
//! to every pane in it), is refused.
//!
//! After a send the window is discharged exactly as if Mack had looked at
//! it: agent-tab-indicator.sh's own `clear-current <window>` (the focus
//! hook's entry point; needs-input → idle with `@agent_pending` stamped),
//! through `run-shell` so it runs with the server's `$TMUX`. Without it a
//! denied prompt (no PostToolUse follows) kept its card, and a click on it
//! during a long allowed tool would answer the next prompt.
//! CODEX (`@agent_kind` codex, its PermissionRequest hook raised the gate):
//! its own approval overlay, read by [`detect_codex`]. As Codex 0.177.4
//! draws it (captured live, `fixtures/codex_*.txt`):
//!
//! ```text
//!   Would you like to run the following command?      (or "… make the
//!                                                       following edits?",
//!   Reason: May I create hello.txt in the workspace?   "Do you want to
//!                                                       approve network …",
//!   $ touch hello.txt                                  "… grant these
//!                                                       permissions?")
//! › 1. Yes, proceed (y)
//!   2. Yes, and don't ask again for commands that start with `touch hello.txt` (p)
//!   3. No, and tell Codex what to do differently (esc)
//!
//!   Press enter to confirm or esc to cancel
//! ```
//!
//! - allow: the digit of the single-use yes (`Yes, proceed`, `Yes, just
//!   this once`, `Yes, grant these permissions for this turn`; never a
//!   "don't ask again" or session-wide one). Codex's list takes a digit as
//!   the pick of that row wherever its `›` is (it has no editable rows), so
//!   there is no pointer rule.
//! - deny: Esc, the overlay's cancel (the `No, and tell Codex what to do
//!   differently (esc)` row: the turn stops and waits for Mack, as Claude's
//!   Esc does).
//!
//! Only an overlay under one of Codex's approval headlines (run a command,
//! make edits, grant permissions, network access; [`read_codex`]), and only
//! when it asks what the card shows ([`codex_matches`]): the window's
//! `@agent_detail` is the LATEST PermissionRequest, but Codex queues
//! approvals (parallel tool calls, a subagent's gate on its parent's tab),
//! so the screen can show an earlier one. Its `$ ` command, its edits'
//! destinations, its network host or its permissions' reason must be the
//! detail's, else nothing is sent ("its screen shows another prompt").
//! request_user_input's picker, MCP forms, stdin approvals and a clipped
//! overlay (its headline scrolled off) are refused. After an answer the
//! pane is read again: the next queued overlay drawn in its place keeps
//! the tab needs-input, its card up ([`next_codex`]), naming that command
//! when it is one ([`renew_codex`]: Codex fires no PermissionRequest for a
//! queued approval); none, the window is discharged as for Claude.
//!
//! Why keys and not Codex's PermissionRequest hook (whose output can carry
//! allow / deny): Codex runs that hook BEFORE it draws the overlay and
//! awaits it (codex-rs/hooks/src/events/permission_request.rs), so a hook
//! waiting for the sidebar's answer would keep the overlay off Mack's tab
//! and he could no longer answer there. Keys into the drawn overlay leave
//! both places working, as for Claude.
//!
//! OpenCode, Grok, Copilot and agy are refused (their own approval dialogs
//! are not read here): go to it.
//!
//! The command line refuses through notify.sh (a toast in the sidebar, else
//! tmux's message; `$NOTIFY_SH` names another, as agent-jump.sh), exit 1;
//! the sidebar and the menu say the refusal on their own message line.
//!
//! A caller outside agent-ui (CuaNotch's Allow / Deny buttons) names the
//! prompt it drew with `--since <raw>` / `--detail <raw>`: the window's
//! `@agent_since` and `@agent_detail` exactly as tmux gave them when it drew.
//! Either one that no longer matches the window ([`Seen`]: the since's first
//! word, numerically when both are numbers; the detail [`sanitize`]d and
//! trimmed) is refused as `that prompt changed · look again`, exit 1. The
//! match is against the snapshot whose raw values [`plan`]'s guard pins, so
//! a re-ask between that read and the send is still refused by tmux itself.
//! An unknown flag, or one of these without its value, is a usage error
//! (exit 2), which older CuaNotch builds take as "fall back".
//!
//! `--nonce <value>` names the gate itself: the window's
//! `@agent_prompt_nonce` (docs/agent-tab-indicator.md) as the caller read it,
//! which two gates with the same detail never share and a look never moves.
//! It is read afresh before anything else and is one more value of
//! [`plan_nonce`]'s guard, so tmux compares it in the command that sends the
//! keys. Another nonce, or none on the window (it cannot say which prompt is
//! up), or an empty value: `not the prompt you answered`, exit
//! [`NONCE_EXIT`], nothing sent. A nonce answers ONCE: the command that
//! sends the keys first adds it to the window's [`SPENT`] list, and its
//! condition refuses a nonce already there (`already answered`, the same
//! exit), so a request sent twice cannot answer the next dialog.
//! With a nonce, Claude's dialog must also not be another tool's than the
//! window's `@agent_detail` names ([`claude_matches`], [`Refusal::Mismatch`],
//! exit 1): the nonce pins the window's options, and Claude can draw a
//! dialog no hook tells of over the gate they name. An answer without a nonce
//! (the sidebar, the menu, CuaNotch) is not checked for that.
//! `@agent_prompt_nonce` itself is left alone: the indicator publishes it
//! from `@agent_prompt_open`, where the gate stays until its tool ends, and
//! would publish it again. tmux not answering the read is an ordinary
//! refusal (exit 1). A build without the flag exits 2 on it.
//!
//! [`sanitize`]: crate::text::sanitize

use crate::actions::{sh_quote, Actions, PANE_GONE};
use crate::proc;
use crate::tmux::{Snapshot, Tmux, Window};
use crate::view::Agent;
use std::process::{Command, ExitCode};
use std::time::Duration;

const USAGE: &str =
    "usage: agent-ui answer <window_id> allow|deny [--client <tty>] [--since <raw @agent_since>] [--detail <raw @agent_detail>] [--nonce <@agent_prompt_nonce>]";

/// The exit status of an answer refused for its `--nonce` (any other
/// refusal: 1; usage: 2).
pub const NONCE_EXIT: u8 = 3;

/// Window option, agent-ui's own: the last nonces answered, `.<nonce>.`
/// each, newest last, at most [`SPENT_MAX`] characters.
pub const SPENT: &str = "@agent_prompt_nonce_spent";
const SPENT_MAX: usize = 144;

/// A value that can be a nonce: letters and digits only (16 hex digits as
/// minted), so it is itself in a tmux format, a glob and a command string.
fn nonce_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Allow (the single-use Yes) or deny (Esc).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny,
}

impl Verdict {
    pub fn parse(s: &str) -> Option<Verdict> {
        match s {
            "allow" => Some(Verdict::Allow),
            "deny" => Some(Verdict::Deny),
            _ => None,
        }
    }

    /// The past tense the message line says.
    fn done(self) -> &'static str {
        match self {
            Verdict::Allow => "allowed",
            Verdict::Deny => "denied",
        }
    }
}

/// A permission dialog [`detect`] read off the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dialog {
    /// The number of the option that reads exactly `Yes`.
    pub yes: u8,
    /// The number of the `No` option (always the last).
    pub no: u8,
}

/// Why [`detect`] saw no dialog to answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No "Do you want to …" with options under it at the bottom of the
    /// screen: answered already, or never there.
    NoDialog,
    /// AskUserQuestion's picker (its own options, "Type something.", "Chat
    /// about this", "Enter to select"): a question, not a permission.
    Question,
    /// A dialog, but not one this knows how to answer (no plain `Yes`, no
    /// `No` last, options out of order, something under it).
    Unknown,
    /// The dialog, but its top (the rule it starts with) is not on screen:
    /// taller than its pane, so what it asks for cannot be seen whole.
    OffScreen,
    /// The dialog, but the select's `❯` is not on its `Yes` line.
    Pointer,
    /// The dialog, but for another request than the card's (the window's
    /// `@agent_detail`). Codex: one queued behind it, or a kind not read.
    /// Claude, for an answer by nonce: another tool's.
    Mismatch,
}

impl Refusal {
    pub fn words(self) -> &'static str {
        match self {
            Refusal::NoDialog => "no permission prompt on screen",
            Refusal::Question => "that's a question, not a permission prompt",
            Refusal::Unknown => "can't read that prompt's options",
            Refusal::OffScreen => "the top of that prompt is off screen · answer it in its tab",
            Refusal::Pointer => "its cursor is off Yes · answer it in its tab",
            Refusal::Mismatch => "its screen shows another prompt · answer it in its tab",
        }
    }
}

/// A line without its frame: whitespace and an old-style box's `│` sides.
fn bare(l: &str) -> &str {
    l.trim().trim_matches('│').trim()
}

/// Claude Code's select pointer.
const POINTER: char = '❯';

/// `❯ 1. Yes` / `  3. No` → (3, "No", pointed): a numbered option, and
/// whether the select's pointer is on it.
fn option(l: &str) -> Option<(u8, &str, bool)> {
    let b = bare(l);
    let s = b.trim_start_matches(POINTER).trim_start();
    let (n, label) = s.split_once(". ")?;
    if n.len() != 1 || !n.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    Some((n.parse().ok()?, label.trim(), b.starts_with(POINTER)))
}

/// Text only AskUserQuestion's picker draws: its two own rows, and its
/// footer (whose case differs between builds).
fn picker_mark(l: &str) -> bool {
    l.contains("Type something") || l.contains("Chat about this") || l.to_lowercase().contains("enter to select")
}

/// The part of a permission dialog's footer every version draws.
const ESC: &str = "esc to cancel";

/// The footer Claude Code draws under a permission dialog's options, its
/// lines joined when `wrapped`: `Esc to cancel · Tab to amend`, or key hints in
/// any order with that one among them (`tab to amend · ctrl+x ctrl+k twice
/// to stop background agents · esc to cancel`).
fn is_footer(s: &str, wrapped: bool) -> bool {
    let s = s.to_lowercase();
    let mut hints = s.split('·').map(str::trim);
    (!wrapped && s.starts_with(ESC)) || (hints.clone().any(|h| h == ESC) && hints.all(|h| h.contains(" to ")))
}

/// The rule Claude Code starts a dialog with (or an old-style box's top): a
/// line of `─` from the first column, to the side panel's `│` when there is
/// one. Some(that edge's column, None without a panel); None for any other
/// line (the dialog's own lines are all indented, its inner rules `╌`).
fn top_rule(l: &str) -> Option<Option<usize>> {
    let l = l.trim_end();
    let l = l.strip_prefix('╭').unwrap_or(l);
    let rest = l.trim_start_matches('─');
    let n = l.chars().count() - rest.chars().count();
    match rest.chars().next() {
        _ if n < 10 => None,
        None => Some(None),
        Some('╮') if rest.chars().count() == 1 => Some(None),
        Some('│') => Some(Some(n)),
        _ => None,
    }
}

/// `l` left of the side panel, whose `│` is at column `edge`. A line without
/// it there is whole.
fn left_of(l: &str, edge: Option<usize>) -> &str {
    let mut col = 0;
    for (i, c) in l.char_indices() {
        match edge {
            Some(e) if col < e => col += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0),
            Some(e) if col == e && c == '│' => return &l[..i],
            _ => break,
        }
    }
    l
}

/// The rule under a dialog's footer, with the session's title in it.
fn closing_rule(l: &str) -> bool {
    l.starts_with("──") && l.trim_end().ends_with('─')
}

/// Read Claude Code's permission dialog off a `capture-pane -p` of the
/// visible screen. It must be the LAST thing drawn: the last line starting
/// "Do you want to", numbered options under it (1, 2, … in order) with one
/// that reads exactly `Yes` and a `No…` one last, then nothing but blank
/// lines, a wrapped option's indented continuation, the footer
/// ([`is_footer`]) and the rule that closes it. Anything else (the input box
/// back under it, a picker's marks) is a refusal; so is the select's `❯`
/// anywhere but on `Yes`, and a dialog whose top ([`top_rule`]) is not on
/// screen. A side panel right of the dialog is not read ([`left_of`]).
pub fn detect(capture: &str) -> Result<Dialog, Refusal> {
    read_claude(capture).map(|(d, _)| d)
}

/// [`detect`]'s dialog, and its text from under its top rule to its
/// question, that one included ([`claude_matches`]): each line [`bare`].
fn read_claude(capture: &str) -> Result<(Dialog, Vec<&str>), Refusal> {
    let lines: Vec<&str> = capture.lines().collect();
    // The question, and its dialog's top: the nearest rule above it.
    let found = (0..lines.len()).rev().find_map(|q| {
        // Most lines are not it, panel or no panel.
        if !lines[q].contains("Do you want to ") {
            return None;
        }
        let top = lines[..q].iter().enumerate().rev().find_map(|(i, l)| top_rule(l).map(|edge| (i, edge)));
        bare(left_of(lines[q], top.and_then(|t| t.1))).starts_with("Do you want to ").then_some((q, top))
    });
    let Some((q, top)) = found else {
        // Its options and footer alone: even the question is off screen.
        let picker = lines.iter().any(|l| picker_mark(l));
        let row = |l: &&str| option(l).is_some_and(|(_, t, pointed)| pointed && t == "Yes");
        let cut = !picker && lines.iter().any(row) && lines.iter().any(|l| is_footer(bare(l), false));
        return Err(if cut { Refusal::OffScreen } else { Refusal::NoDialog });
    };
    let edge = top.and_then(|t| t.1);
    let body: Vec<&str> = lines[q + 1..].iter().map(|l| left_of(l, edge)).collect();
    if body.iter().any(|l| picker_mark(l)) {
        return Err(Refusal::Question);
    }
    let opts: Vec<(usize, u8, &str, bool)> =
        body.iter().enumerate().filter_map(|(i, l)| option(l).map(|(n, t, p)| (i, n, t, p))).collect();
    if opts.is_empty() {
        return Err(Refusal::NoDialog);
    }
    if top.is_none() && opts[0].2.starts_with("Yes") {
        return Err(Refusal::OffScreen);
    }
    if opts.iter().enumerate().any(|(k, o)| usize::from(o.1) != k + 1) {
        return Err(Refusal::Unknown);
    }
    let yes_opt = opts.iter().find(|o| o.2 == "Yes").ok_or(Refusal::Unknown)?;
    let yes = yes_opt.1;
    // A line under it that is no option: the rest of a longer label.
    if body.get(yes_opt.0 + 1).is_some_and(|l| !bare(l).is_empty() && option(l).is_none()) {
        return Err(Refusal::Unknown);
    }
    let &(last_at, no, label, _) = opts.last().expect("not empty");
    let no_word = label == "No" || label.starts_with("No,") || label.starts_with("No ");
    if !no_word || no <= yes {
        return Err(Refusal::Unknown);
    }
    // Under the last option: its wrapped tail, blanks, the footer (a
    // paragraph) and its closing rule; nothing else.
    let mut under = body[last_at + 1..].iter().peekable();
    let (mut footer, mut closed) = (false, false);
    while let Some(l) = under.next() {
        if bare(l).is_empty() || (l.starts_with("    ") && !closed) {
            continue;
        }
        if footer && !closed && closing_rule(l) {
            closed = true;
            continue;
        }
        let mut para = bare(l).to_string();
        let mut wrapped = false;
        // Its wrapped lines have the dialog's one-space indent (the input
        // box starts at the first column, the status line at the third).
        // Once it is whole, nothing more belongs to it.
        while !is_footer(&para, wrapped) {
            let Some(more) = under.next_if(|l| l.starts_with(' ') && l[1..].starts_with(|c: char| c != ' ' && c != POINTER)) else {
                break;
            };
            wrapped = true;
            para.push(' ');
            para.push_str(bare(more));
        }
        if footer || !is_footer(&para, wrapped) {
            return Err(Refusal::Unknown);
        }
        footer = true;
    }
    if !yes_opt.3 {
        return Err(Refusal::Pointer);
    }
    let from = top.map_or(0, |t| t.0 + 1);
    let head = lines[from..=q].iter().map(|l| bare(left_of(l, edge))).collect();
    Ok((Dialog { yes, no }, head))
}

/// What asks, as far as a detail's first word or a dialog's title says.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asker {
    Bash,
    /// Edit, MultiEdit, Write, NotebookEdit.
    File,
    Fetch,
    /// An MCP tool, by its server ([`server_key`]).
    Mcp(String),
    /// A sandboxed command's connection: no tool call, no PermissionRequest.
    Network,
    /// Not known here.
    Unknown,
}

/// An MCP server as both its tools' names (`mcp__claude_ai_Gmail__…`) and
/// its dialogs (`claude.ai Gmail — …`) give it.
fn server_key(s: &str) -> String {
    s.trim().chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

/// The tool a Claude gate's detail (sanitized) names. None when it names
/// none: empty, or a Notification's sentence. agent-tab-indicator.sh writes
/// `<tool_name> <arg>` from a PermissionRequest, else the name in `Claude
/// needs your permission to use <name>` (`Fetch`, `pty - run (MCP)`), else
/// the whole message.
fn claude_ask(d: &str) -> Option<Asker> {
    let tool = d.split(' ').next().unwrap_or(d);
    if let Some(rest) = tool.strip_prefix("mcp__") {
        return Some(Asker::Mcp(server_key(rest.split("__").next().unwrap_or(rest))));
    }
    let known = match tool {
        "Bash" => Some(Asker::Bash),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" | "Update" | "Create" => Some(Asker::File),
        "WebFetch" | "Fetch" => Some(Asker::Fetch),
        _ => None,
    };
    let mcp = d.strip_suffix("(MCP)").and_then(|n| n.split_once(" — ").or_else(|| n.split_once(" - ")));
    match (known, mcp) {
        // `Bash echo a - b (MCP)` is a command; `Fetch - get (MCP)` a server.
        (Some(k), Some((server, _))) if server != tool => Some(k),
        (_, Some((server, _))) => Some(Asker::Mcp(server_key(server))),
        (Some(k), None) => Some(k),
        // "Claude needs your input", "A sandboxed command needs network access".
        (None, None) => {
            let word = tool.starts_with(|c: char| c.is_ascii_uppercase()) && tool.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            (word && !matches!(tool, "Claude" | "A")).then_some(Asker::Unknown)
        }
    }
}

/// Who a dialog's title (its first line, less ` · from the … agent` and a
/// right-aligned hint) says is asking.
fn dialog_asker(head: &[&str]) -> Asker {
    let mut lines = head.iter().filter(|l| !l.is_empty());
    let title = lines.next().map_or("", |l| l.split(" · ").next().unwrap_or(l).split("   ").next().unwrap_or(l).trim());
    if title.starts_with("Network request") || head.last().is_some_and(|q| q.starts_with("Do you want to allow this connection")) {
        return Asker::Network;
    }
    if title.starts_with("Bash command") {
        return Asker::Bash;
    }
    if ["Edit file", "Create file", "Overwrite file", "Edit notebook"].iter().any(|t| title.starts_with(t)) {
        return Asker::File;
    }
    if title == "Fetch" {
        return Asker::Fetch;
    }
    if title == "Tool use" {
        // `pty — Run shell command Tool: (MCP)`, wrapped or not, above the
        // first inner rule.
        let name = lines.take_while(|l| !l.starts_with('╌')).copied().collect::<Vec<_>>().join(" ");
        if let Some((server, _)) = name.split_once(" — ").or_else(|| name.split_once(" - ")).filter(|_| name.contains("(MCP)")) {
            return Asker::Mcp(server_key(server));
        }
    }
    Asker::Unknown
}

/// The dialog (`head`, [`read_claude`]'s) can be the one the window's
/// `@agent_detail` names, by the tool alone: its command, file or address is
/// not compared. False when both name a known kind of tool and the kinds
/// differ, or an MCP tool of another server; and for a sandboxed command's
/// connection under a detail that names any tool, since no hook tells of
/// that dialog and the detail is then some other gate's. A Bash detail goes
/// with an edit's dialog too (`sed -i` is drawn as the edit it makes). A tool
/// or a title not known here, or a detail that names none, is not compared.
fn claude_matches(head: &[&str], detail: &str) -> bool {
    let d = crate::text::sanitize(detail);
    let Some(asker) = claude_ask(d.trim()) else { return true };
    match (&asker, &dialog_asker(head)) {
        (_, Asker::Network) => false,
        (Asker::Unknown, _) | (_, Asker::Unknown) | (Asker::Bash, Asker::File) => true,
        (a, b) => a == b,
    }
}

/// Codex's select pointer.
const CODEX_POINTER: char = '\u{203A}';

/// The footer Codex draws under its approval overlay, whole (a narrow pane
/// wraps it: "Press enter to confirm or esc to" / "cancel"); a subagent's
/// gate on its parent's tab adds " or o to open thread".
const CODEX_FOOTER: &str = "Press enter to confirm or esc to";
const CODEX_FOOTERS: [&str; 2] =
    ["Press enter to confirm or esc to cancel", "Press enter to confirm or esc to cancel or o to open thread"];

/// Text only Codex's request_user_input picker draws (its question's
/// footer, and its "Submit with unanswered questions?" confirmation's).
const CODEX_QUESTION_MARKS: [&str; 2] = ["enter to submit answer", "Press enter to confirm or esc to go back"];

/// Codex's single-use approvals, the only rows allow picks (the label as
/// drawn, its shortcut hint off).
const CODEX_YES: [&str; 3] = ["Yes, proceed", "Yes, just this once", "Yes, grant these permissions for this turn"];

/// What a Codex approval overlay asks, from its headline (Codex 0.177.4's
/// `approval_overlay.rs` titles), and what its header names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodexAsk {
    /// "Would you like to run the following command?": the `$ ` command,
    /// its lines (wrapped or many) joined with spaces.
    Run(String),
    /// "Would you like to make the following edits?": the `Destination: `
    /// paths (absolute; a wrapped one joined).
    Edits(Vec<String>),
    /// "Do you want to approve network access to "<host>"?": the host.
    Network(String),
    /// "Would you like to grant these permissions?": the `Reason: ` ("" none).
    Permissions(String),
    /// "Would you like to send input to terminal …?": never answered here
    /// (its hook detail does not name the input).
    Stdin,
}

/// The headlines, as each starts (short enough to fit before a narrow
/// pane wraps it).
const CODEX_HEADINGS: [&str; 5] = [
    "Would you like to run the following",
    "Would you like to make the following",
    "Would you like to grant these permissions",
    "Would you like to send input to",
    "Do you want to approve network access",
];

/// A Codex approval overlay [`read_codex`] read off the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexOverlay {
    pub dialog: Dialog,
    pub ask: CodexAsk,
}

/// `› 1. Yes, proceed (y)` / `  3. No, … (esc)` → (3, label): a numbered
/// row of Codex's list (its pointer, if any, at the start).
fn codex_option(l: &str) -> Option<(u8, &str)> {
    let s = l.trim_start().trim_start_matches(CODEX_POINTER).trim_start();
    let (n, label) = s.split_once(". ")?;
    if n.is_empty() || n.len() > 2 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((n.parse().ok()?, label.trim()))
}

/// A row's label without its trailing shortcut hint (` (y)`, ` (esc)`).
fn codex_label(label: &str) -> &str {
    match label.rfind(" (") {
        Some(i) if label.ends_with(')') && !label[i + 2..label.len() - 1].contains(['(', ')']) => label[..i].trim_end(),
        _ => label,
    }
}

/// Read Codex's approval overlay off a `capture-pane -p` of the visible
/// screen. It must be the LAST thing drawn: the footer ([`CODEX_FOOTERS`],
/// maybe wrapped) with nothing but its wrapped tail and blank lines under
/// it; right above it (blank lines between allowed) a block of numbered
/// rows 1, 2, … in order (a wrapped row's indented tail inside it) with one
/// single-use yes ([`CODEX_YES`]) and a `No…` row last; and above that, with
/// no other footer between, one of Codex's approval headlines
/// ([`CODEX_HEADINGS`]) and the header it names the request in. A
/// request_user_input picker is [`Refusal::Question`]; no footer,
/// [`Refusal::NoDialog`]; anything else (a clipped overlay whose headline
/// scrolled off, an MCP form) [`Refusal::Unknown`].
pub fn read_codex(capture: &str) -> Result<CodexOverlay, Refusal> {
    let lines: Vec<&str> = capture.lines().collect();
    let tail_from = |k: usize| lines[k..].iter().map(|l| l.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
    let Some(f) = lines.iter().rposition(|l| l.trim().starts_with(CODEX_FOOTER)) else {
        return Err(if lines.iter().any(|l| CODEX_QUESTION_MARKS.iter().any(|m| l.contains(m))) {
            Refusal::Question
        } else {
            Refusal::NoDialog
        });
    };
    let footer = tail_from(f);
    if footer == CODEX_QUESTION_MARKS[1] {
        return Err(Refusal::Question);
    }
    if !CODEX_FOOTERS.contains(&footer.as_str()) {
        return Err(Refusal::Unknown);
    }
    // The rows' block: up from the footer over blanks, then over rows and
    // their wrapped tails (indented, not a row) to the first other line.
    let mut i = f;
    while i > 0 && lines[i - 1].trim().is_empty() {
        i -= 1;
    }
    let end = i;
    while i > 0 {
        let l = lines[i - 1];
        let tail = l.starts_with("    ") && !l.trim().is_empty();
        if codex_option(l).is_none() && !tail {
            break;
        }
        i -= 1;
    }
    let mut opts: Vec<(u8, String)> = Vec::new();
    for l in &lines[i..end] {
        match codex_option(l) {
            Some((n, label)) => opts.push((n, label.to_string())),
            None => match opts.last_mut() {
                Some(o) => {
                    o.1.push(' ');
                    o.1.push_str(l.trim());
                }
                // A tail before any row: not a block this knows.
                None => return Err(Refusal::Unknown),
            },
        }
    }
    if opts.len() < 2 || opts.iter().enumerate().any(|(k, o)| usize::from(o.0) != k + 1) {
        return Err(Refusal::Unknown);
    }
    let yes = opts.iter().find(|o| CODEX_YES.contains(&codex_label(&o.1))).ok_or(Refusal::Unknown)?.0;
    let (no, label) = opts.last().map(|o| (o.0, codex_label(&o.1))).expect("not empty");
    if !(label == "No" || label.starts_with("No,") || label.starts_with("No ")) || no <= yes {
        return Err(Refusal::Unknown);
    }
    // The headline: the last one above the rows, no other overlay's footer
    // between (a clipped header, `[… N lines]`, has none: refused).
    let h = lines[..i].iter().rposition(|l| CODEX_HEADINGS.iter().any(|t| l.trim().starts_with(t))).ok_or(Refusal::Unknown)?;
    if lines[h + 1..i].iter().any(|l| l.trim().starts_with(CODEX_FOOTER)) {
        return Err(Refusal::Unknown);
    }
    let ask = codex_ask(&lines[h..i])?;
    Ok(CodexOverlay { dialog: Dialog { yes, no }, ask })
}

/// The ask of an overlay from its headline down to its rows: the headline
/// (wrapped lines up to the first blank one) picks the kind, the header's
/// labelled lines say what it names.
fn codex_ask(head: &[&str]) -> Result<CodexAsk, Refusal> {
    let para = |from: usize| -> (String, usize) {
        let mut k = from;
        let mut v = Vec::new();
        while k < head.len() && !head[k].trim().is_empty() {
            v.push(head[k].trim());
            k += 1;
        }
        (v.join(" "), k)
    };
    let (title, _) = para(0);
    // A labelled header line (`Reason: …`) and its wrapped tail, up to a
    // blank line or the next labelled one.
    let labelled = |label: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut k = 0;
        while k < head.len() {
            if let Some(first) = head[k].trim().strip_prefix(label) {
                let mut v = first.to_string();
                k += 1;
                while k < head.len() && !head[k].trim().is_empty() && !head[k].trim().starts_with("Destination: ") {
                    v.push(' ');
                    v.push_str(head[k].trim());
                    k += 1;
                }
                out.push(v);
            } else {
                k += 1;
            }
        }
        out
    };
    if title.starts_with(CODEX_HEADINGS[0]) {
        // The command: from its `$ ` line to the rows.
        let at = head.iter().position(|l| l.trim().starts_with("$ ")).ok_or(Refusal::Unknown)?;
        let cmd: Vec<&str> = head[at..].iter().map(|l| l.trim()).filter(|t| !t.is_empty()).collect();
        let cmd = cmd.join(" ");
        return Ok(CodexAsk::Run(cmd.trim_start_matches("$ ").to_string()));
    }
    if title.starts_with(CODEX_HEADINGS[1]) {
        return Ok(CodexAsk::Edits(labelled("Destination: ")));
    }
    if title.starts_with(CODEX_HEADINGS[2]) {
        return Ok(CodexAsk::Permissions(labelled("Reason: ").into_iter().next().unwrap_or_default()));
    }
    if title.starts_with(CODEX_HEADINGS[3]) {
        return Ok(CodexAsk::Stdin);
    }
    // Network: the host between the headline's quotes.
    let (a, b) = (title.find('"'), title.rfind('"'));
    match (a, b) {
        (Some(a), Some(b)) if b > a + 1 => Ok(CodexAsk::Network(title[a + 1..b].to_string())),
        _ => Err(Refusal::Unknown),
    }
}

/// Text as the comparison sees it: no whitespace, no control or invisible
/// characters, and none of what agent-tab-indicator.sh's DETAIL_JQ drops
/// (`"` `#` `%`) or adds (`…`), so a wrapped overlay line and the hook's
/// one-line, cut-at-80 detail compare equal.
fn squash(s: &str) -> String {
    let invisible = |c: char| matches!(c as u32, 8203..=8207 | 8234..=8238 | 8288..=8297 | 65279 | 1564 | 8232 | 8233);
    s.chars().filter(|&c| !c.is_whitespace() && !c.is_control() && !invisible(c) && !matches!(c, '"' | '#' | '%' | '…')).collect()
}

/// The overlay asks what the window's `@agent_detail` (raw, the LATEST
/// PermissionRequest's: `<tool> <arg>`, cut at 80 with `…`) names. A
/// cut detail matches the start of the overlay's text, a whole one all of
/// it. Run: `Bash <command>` against the `$ ` command; network: `Bash
/// <command>` naming the host; edits: `apply_patch <patch>`, its first
/// `*** … File: <path>` among the destinations; permissions:
/// `request_permissions <reason>` against the `Reason: `. Anything else
/// (stdin, another tool's detail) does not match.
pub fn codex_matches(ask: &CodexAsk, detail: &str) -> bool {
    let d = crate::text::sanitize(detail);
    let d = d.trim();
    let cut = d.ends_with('…');
    let same = |want: &str, have: &str| {
        let (w, h) = (squash(want), squash(have));
        !w.is_empty() && if cut { h.starts_with(&w) } else { h == w }
    };
    match ask {
        CodexAsk::Run(cmd) => d.strip_prefix("Bash ").is_some_and(|arg| same(arg, cmd)),
        CodexAsk::Network(host) => {
            d.starts_with("Bash ") && !squash(host).is_empty() && squash(d).contains(&squash(host))
        }
        CodexAsk::Edits(dests) => {
            let Some(arg) = d.strip_prefix("apply_patch ") else { return false };
            let Some(rest) = ["*** Add File: ", "*** Update File: ", "*** Delete File: "]
                .iter()
                .filter_map(|m| arg.find(m).map(|at| (at, &arg[at + m.len()..])))
                .min_by_key(|(at, _)| *at)
                .map(|(_, rest)| rest)
            else {
                return false;
            };
            let tok = rest.split_whitespace().next().unwrap_or("");
            // The detail was cut inside the path: only its start is known.
            let whole = !(cut && rest.trim_end().trim_end_matches('…').trim_end() == tok.trim_end_matches('…'));
            let path = squash(tok);
            if path.is_empty() {
                return false;
            }
            // Whole path components: a relative path ends a destination
            // (an absolute one is it); a cut one starts there.
            let rel = format!("/{}", path.trim_start_matches("./"));
            dests.iter().map(|x| squash(x)).any(|x| {
                if whole { x == path || x.ends_with(&rel) } else { x.starts_with(&path) || x.contains(&rel) }
            })
        }
        CodexAsk::Permissions(reason) => match d.strip_prefix("request_permissions") {
            Some(rest) if squash(rest).is_empty() => squash(reason).is_empty(),
            Some(rest) => same(rest, reason),
            None => false,
        },
        CodexAsk::Stdin => false,
    }
}

/// [`read_codex`]'s dialog alone.
pub fn detect_codex(capture: &str) -> Result<Dialog, Refusal> {
    read_codex(capture).map(|o| o.dialog)
}

/// The dialog of an agent of `kind` whose window's raw `@agent_detail` is
/// `detail`, on `capture`: Claude Code's ([`detect`]), or Codex's overlay
/// ([`read_codex`]) asking what the detail names ([`codex_matches`]; else
/// [`Refusal::Mismatch`]: Codex queues approvals, so with parallel tool
/// calls or a subagent's gate the detail, the LATEST request, can name one
/// the screen does not show yet). `by_nonce`: the caller named the gate by
/// its nonce and cannot see the pane (the phone), so Claude's dialog must
/// not be another tool's than the detail's either ([`claude_matches`]).
pub fn detect_for(kind: &str, capture: &str, detail: &str, by_nonce: bool) -> Result<Dialog, Refusal> {
    if kind.trim() != "codex" {
        let (d, head) = read_claude(capture)?;
        return if by_nonce && !claude_matches(&head, detail) { Err(Refusal::Mismatch) } else { Ok(d) };
    }
    let o = read_codex(capture)?;
    if codex_matches(&o.ask, detail) { Ok(o.dialog) } else { Err(Refusal::Mismatch) }
}

/// What `send-keys` gets for `v`: the Yes option's digit, or Escape.
pub fn keys(d: Dialog, v: Verdict) -> Vec<String> {
    match v {
        Verdict::Allow => vec![d.yes.to_string()],
        Verdict::Deny => vec!["Escape".into()],
    }
}

/// The card of an agent a permission prompt is waiting on, that the sidebar
/// and the menu offer allow / deny for: the prompt ON SCREEN (the library's
/// `dialog` verdict for a permission gate, [`Agent::prompt_up`]; an
/// idle + fresh `@agent_pending` window counts: the stamp is set when Mack
/// focuses the tab, not when he answers), a `perm` detail, Claude or Codex.
pub fn answerable(a: &Agent) -> bool {
    a.prompt_up && a.detail_kind == "perm" && matches!(a.kind.as_str(), "claude" | "codex")
}

/// The window's own refusal, before any pane is read: not an agent this can
/// answer for, or no permission gate as its last event.
fn refuse_window(w: &Window) -> Option<String> {
    match w.kind.as_str() {
        "claude" | "codex" => {}
        "grok" => return Some(format!("{}: answer Grok prompts in its tab", w.label)),
        "copilot" => return Some(format!("{}: answer Copilot prompts in its tab", w.label)),
        "agy" => return Some(format!("{}: answer Antigravity prompts in its tab", w.label)),
        _ => return Some(format!("{}: not a Claude or Codex agent", w.label)),
    }
    // The library's `dialog` verdict for a permission gate
    // ([`Window::perm_dialog`]): one answered here is discharged (idle, its
    // ask gone), so a second click on its card can never reach the prompt
    // after it. (A focused tab's idle + fresh @agent_pending still has its
    // prompt up: answerable.)
    (w.detail_kind != "perm" || !w.perm_dialog()).then(|| format!("{}: no permission prompt pending", w.label))
}

/// Which prompt a card or row showed: its `@agent_since` epoch and its
/// detail (as the view sanitized it). A new prompt, even for the same tool,
/// has a new `@agent_since`.
pub fn prompt_key(a: &Agent) -> String {
    format!("{} {}", a.since.unwrap_or(0), a.detail)
}

/// [`prompt_key`] of a snapshot row (the same sanitizing as the view's).
fn window_prompt(w: &Window) -> String {
    format!("{} {}", w.since_t.unwrap_or(0), crate::text::sanitize(&w.detail))
}

/// The prompt an outside caller drew (`--since` / `--detail`): the window's
/// raw `@agent_since` and `@agent_detail` as it read them, either one
/// optional (None: not checked).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen<'a> {
    pub since: Option<&'a str>,
    pub detail: Option<&'a str>,
}

impl Seen<'_> {
    /// Nothing named: the check is off.
    pub const NONE: Seen<'static> = Seen { since: None, detail: None };

    /// Each value given is still the window's ([`same_since`],
    /// [`same_detail`] against the snapshot row).
    pub fn matches(&self, w: &Window) -> bool {
        self.since.is_none_or(|s| same_since(s, &w.since)) && self.detail.is_none_or(|d| same_detail(d, &w.detail))
    }

    fn given(&self) -> bool {
        self.since.is_some() || self.detail.is_some()
    }
}

/// Two `@agent_since` values name the same moment: their first words
/// (`<epoch> <state>` → `<epoch>`), compared as numbers when both are
/// (integers exactly, else finite floats: `1700000000` = `1700000000.0`),
/// else as text.
pub fn same_since(a: &str, b: &str) -> bool {
    let word = |s: &str| s.split_whitespace().next().unwrap_or("").to_string();
    let (a, b) = (word(a), word(b));
    if let (Ok(x), Ok(y)) = (a.parse::<i64>(), b.parse::<i64>()) {
        return x == y;
    }
    let float = |s: &str| s.parse::<f64>().ok().filter(|f| f.is_finite());
    match (float(&a), float(&b)) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

/// Two `@agent_detail` values read the same: the sidebar's own
/// [`crate::text::sanitize`] (controls → spaces), whitespace-trimmed.
pub fn same_detail(a: &str, b: &str) -> bool {
    crate::text::sanitize(a).trim() == crate::text::sanitize(b).trim()
}

/// How long a guarded target (a chip, a diff badge) must have sat at a cell
/// before a click there is trusted ([`Arrivals`]).
pub const SETTLE: Duration = Duration::from_millis(400);

/// When each guarded click target first appeared at each cell, across the
/// frames drawn. Per target IDENTITY (an answer chip is its window, its
/// allow / deny and its prompt), not per frame: the spinner and the pulse
/// redraw every 125 ms, so "the frame is old enough" or "the frame before
/// had it" would trust a chip that slid under the pointer two redraws ago.
/// A click is trusted only where the same target has been for
/// [`SETTLE`]. Cards that come and go stack their chips in one column, so
/// this is what keeps a click aimed at a leaving card off the next one's.
#[derive(Debug, Clone)]
pub struct Arrivals<T> {
    since: std::collections::HashMap<(u16, u16), (T, std::time::Instant)>,
}

impl<T> Default for Arrivals<T> {
    fn default() -> Self {
        Arrivals { since: Default::default() }
    }
}

impl<T: Clone + PartialEq> Arrivals<T> {
    /// A frame reached the screen at `now`, with these guarded targets per
    /// cell: a cell keeps its time while the same target stays on it; a new
    /// one (or a cell no longer guarded) starts over.
    pub fn update(&mut self, cells: impl IntoIterator<Item = ((u16, u16), T)>, now: std::time::Instant) {
        let mut next = std::collections::HashMap::new();
        for (cell, t) in cells {
            let at = match self.since.get(&cell) {
                Some((old, at)) if *old == t => *at,
                _ => now,
            };
            next.insert(cell, (t, at));
        }
        self.since = next;
    }

    /// `t` has been at `cell` for [`SETTLE`] or more by `now`.
    pub fn settled(&self, cell: (u16, u16), t: &T, now: std::time::Instant) -> bool {
        self.since.get(&cell).is_some_and(|(old, at)| old == t && now.saturating_duration_since(*at) >= SETTLE)
    }
}

/// The pane values the check and the send must agree on ([`STATE_FMT`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneState {
    pub cursor_y: u32,
    pub history: u32,
    pub in_mode: bool,
    /// `#{pane_mode}`: "copy-mode", "view-mode", "tree-mode", … ("" none).
    pub mode: String,
    /// The window's `synchronize-panes` is on.
    pub sync: bool,
}

/// One `display-message -p` line of [`PaneState`], printed with the capture.
pub const STATE_FMT: &str = "#{cursor_y},#{history_size},#{pane_in_mode},#{pane_mode},#{synchronize-panes}";

impl PaneState {
    pub fn parse(line: &str) -> Option<PaneState> {
        let p: Vec<&str> = line.trim().split(',').collect();
        let [y, h, m, mode, sync] = p.as_slice() else { return None };
        Some(PaneState { cursor_y: y.parse().ok()?, history: h.parse().ok()?, in_mode: *m == "1",
            mode: mode.to_string(), sync: *sync == "1" })
    }
}

/// `s` as literal text inside a tmux format: `#` doubled, `,` and `}`
/// escaped (`#,` `#}`; verified on tmux 3.7 with `{x}`, `a,b`, `x}y`,
/// quotes, `$(…)`, backticks, backslashes). None for text a format cannot
/// carry on one line (a control character).
pub fn fmt_literal(s: &str) -> Option<String> {
    if s.chars().any(char::is_control) {
        return None;
    }
    Some(s.replace('#', "##").replace(',', "#,").replace('}', "#}"))
}

/// The prompt as the snapshot had it, for [`plan`]'s condition: the raw
/// `@agent_since` ("<epoch> needs-input") and `@agent_detail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked<'a> {
    pub since: &'a str,
    pub detail: &'a str,
}

/// The ONE tmux command that answers, from the state read with the
/// capture: `if-shell -F -t <pane> <the same state still> '<keys> ;
/// display-message -p sent' 'display-message -p changed'`. "The same" is
/// the pane (cursor, history, mode, synchronized panes) AND the prompt
/// (`asked`: the window's `@agent_since` and `@agent_detail` as the
/// snapshot read them), so a re-ask between the snapshot and the send is
/// caught by tmux itself. Copy / view mode is cancelled in the same list;
/// another mode or synchronized panes are refused.
pub fn plan(st: &PaneState, d: Dialog, v: Verdict, pane: &str, asked: Asked) -> Result<Vec<String>, &'static str> {
    plan_nonce(st, d, v, pane, asked, None)
}

/// [`plan`], whose condition also wants the window's `@agent_prompt_nonce`
/// to be `nonce`, and not a spent one ([`SPENT`]), when one is given; the
/// send then spends it in the same list, before the keys. Err for a value
/// that is no nonce (empty, or not plain letters and digits).
pub fn plan_nonce(st: &PaneState, d: Dialog, v: Verdict, pane: &str, asked: Asked, nonce: Option<&str>)
    -> Result<Vec<String>, &'static str> {
    if st.sync {
        return Err("its window has synchronize-panes on");
    }
    if st.in_mode && !matches!(st.mode.as_str(), "copy-mode" | "view-mode") {
        return Err("its pane is in a tmux mode");
    }
    let (Some(since), Some(detail)) = (fmt_literal(asked.since), fmt_literal(asked.detail)) else {
        return Err("can't pin down its prompt");
    };
    let eq = |f: &str, v: String| format!("#{{==:#{{{f}}},{v}}}");
    let mut all = vec![
        eq("cursor_y", st.cursor_y.to_string()),
        eq("history_size", st.history.to_string()),
        eq("pane_in_mode", u8::from(st.in_mode).to_string()),
        eq("synchronize-panes", "0".into()),
        eq("@agent_since", since),
        eq("@agent_detail", detail),
    ];
    if let Some(n) = nonce {
        if !nonce_ok(n) {
            return Err("can't pin down its prompt");
        }
        all.push(eq("@agent_prompt_nonce", n.into()));
        all.push(format!("#{{==:#{{m:*.{n}.*,#{{{SPENT}}}}},0}}"));
    }
    // `#{&&:a,b}` takes two: nest them right to left.
    let cond = all.into_iter().rev().reduce(|acc, c| format!("#{{&&:{c},{acc}}}")).expect("not empty");
    let mut then = String::new();
    if let Some(n) = nonce {
        let keep = SPENT_MAX.saturating_sub(n.len() + 2);
        then.push_str(&format!("set-option -w -F -t {pane} {SPENT} '#{{=-{keep}:{SPENT}}}.{n}.' ; "));
    }
    if st.in_mode {
        then.push_str(&format!("send-keys -X -t {pane} cancel ; "));
    }
    then.push_str(&format!("send-keys -t {pane} {} ; display-message -p sent", keys(d, v).join(" ")));
    Ok(["if-shell", "-F", "-t", pane, &cond, &then, "display-message -p changed"].map(String::from).to_vec())
}

/// Answer the permission prompt of window `win` (as the CURRENT snapshot
/// has it): Ok with the message line's words, Err with the refusal.
/// `prompt`: the [`prompt_key`] the click or key saw (None: whatever is
/// pending, the command line's case); another prompt now is refused.
/// Nothing is sent unless [`detect`] confirmed the dialog on the agent's
/// pane, and the pane is still as it was then ([`plan`]).
pub fn answer(actions: &Actions, snap: &Snapshot, win: &str, v: Verdict, prompt: Option<&str>) -> Result<String, String> {
    answer_seen(actions, snap, win, v, prompt, Seen::NONE)
}

/// [`answer`], also refusing unless the window's prompt is still the one
/// `seen` names (the command line's `--since` / `--detail`). That check is
/// against `snap`, whose raw values [`plan`] pins in the send's guard, so a
/// re-ask after `snap` was read is refused at the send too (and said as
/// "that prompt changed" when the window no longer matches `seen`).
pub fn answer_seen(actions: &Actions, snap: &Snapshot, win: &str, v: Verdict, prompt: Option<&str>, seen: Seen)
    -> Result<String, String> {
    answer_nonce(actions, snap, win, v, prompt, seen, None).map_err(Refused::words)
}

/// Why an answer was not sent, in the message line's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The window's `@agent_prompt_nonce` is not the one the caller named,
    /// or that one was answered already.
    Nonce(String),
    /// Anything else.
    Other(String),
}

impl Refused {
    pub fn words(self) -> String {
        match self {
            Refused::Nonce(s) | Refused::Other(s) => s,
        }
    }
}

impl From<String> for Refused {
    fn from(s: String) -> Refused {
        Refused::Other(s)
    }
}

/// What a window says of a nonce ([`gate_of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    /// Its prompt, not answered yet.
    Open,
    /// Its prompt, answered from here already.
    Spent,
    /// Another prompt's, or none is known.
    Other,
    /// tmux did not answer.
    Unknown,
}

/// The window's `@agent_prompt_nonce` and [`SPENT`], now, against `nonce`
/// (a value that is no nonce never matches: an unset option reads empty).
fn gate_of(tmux: &Tmux, win: &str, nonce: &str) -> Gate {
    if !nonce_ok(nonce) {
        return Gate::Other;
    }
    let out = match tmux.run(&["display-message", "-p", "-t", win, &format!("#{{@agent_prompt_nonce}}|#{{{SPENT}}}")]) {
        Ok(o) if o.ok() => o.stdout,
        _ => return Gate::Unknown,
    };
    match out.trim_end_matches('\n').split_once('|') {
        Some((now, _)) if now != nonce => Gate::Other,
        Some((_, spent)) if spent.contains(&format!(".{nonce}.")) => Gate::Spent,
        Some(_) => Gate::Open,
        None => Gate::Unknown,
    }
}

/// [`answer_seen`], also refusing ([`Refused::Nonce`]) unless the window's
/// `@agent_prompt_nonce` is `nonce` (the command line's `--nonce`): read
/// afresh first, and compared again by tmux in the send's guard
/// ([`plan_nonce`]).
pub fn answer_nonce(actions: &Actions, snap: &Snapshot, win: &str, v: Verdict, prompt: Option<&str>, seen: Seen,
    nonce: Option<&str>) -> Result<String, Refused> {
    let w = snap.rows(win).next().ok_or_else(|| PANE_GONE.to_string())?;
    let changed = || Refused::Other(format!("{}: that prompt changed · look again", w.label));
    let gate = || nonce.map_or(Gate::Open, |n| gate_of(&actions.tmux, &w.id, n));
    let not_it = |g: Gate| match g {
        Gate::Open => None,
        Gate::Spent => Some(Refused::Nonce(format!("{}: that prompt was already answered", w.label))),
        Gate::Other => Some(Refused::Nonce(format!("{}: not the prompt you answered · look again", w.label))),
        Gate::Unknown => Some(Refused::Other(format!("{}: can't read which prompt is up", w.label))),
    };
    if let Some(why) = not_it(gate()) {
        return Err(why);
    }
    // Before the window's own refusal: a prompt that turned into another
    // kind (perm → ask, the same since, a new detail) is "changed" too.
    if !seen.matches(w) {
        return Err(changed());
    }
    if let Some(why) = refuse_window(w) {
        return Err(why.into());
    }
    if prompt.is_some_and(|p| p != window_prompt(w)) {
        return Err(changed());
    }
    let pane = actions.agent_pane(&w.id, &w.kind)?;
    let tmux = &actions.tmux;
    let out = match tmux.run(&["display-message", "-p", "-t", &pane, STATE_FMT, ";", "capture-pane", "-p", "-t", &pane]) {
        Ok(o) if o.ok() => o.stdout,
        _ => return Err(PANE_GONE.to_string().into()),
    };
    let (first, screen) = out.split_once('\n').unwrap_or((&out, ""));
    let st = PaneState::parse(first).ok_or_else(|| format!("{}: can't read its pane", w.label))?;
    let d = detect_for(&w.kind, screen, &w.detail, nonce.is_some()).map_err(|r| format!("{}: {}", w.label, r.words()))?;
    let asked = Asked { since: &w.since, detail: &w.detail };
    let cmd = plan_nonce(&st, d, v, &pane, asked, nonce).map_err(|e| format!("{}: {e}", w.label))?;
    match tmux.run(&cmd) {
        Ok(o) if o.ok() && o.stdout.trim() == "sent" => {
            // Codex queues approvals and draws the next one at once, with no
            // PermissionRequest of its own: the tab stays needs-input (its
            // card up) while one is on screen ([`next_codex`]).
            if w.kind == "codex" {
                if let Some(next) = next_codex(tmux, &pane, screen) {
                    renew_codex(tmux, &w.id, &next.ask);
                    return Ok(format!("{} {} · another prompt is up", v.done(), w.label));
                }
            }
            discharge(actions, &w.id);
            Ok(format!("{} {}", v.done(), w.label))
        }
        // Refused by the guard: when the caller named its prompt and the
        // window is on another one now, say that (a fresh read, words only;
        // nothing was sent either way).
        Ok(o) if o.ok() => Err(match not_it(gate()) {
            Some(why) => why,
            None if seen.given() && !tmux.snapshot().rows(win).next().is_some_and(|now| seen.matches(now)) => changed(),
            None => format!("{}: its screen changed · try again", w.label).into(),
        }),
        _ => Err(format!("{}: couldn't send the keys", w.label).into()),
    }
}

/// How long [`next_codex`] watches the pane for Codex's redraw.
const CODEX_REDRAW: Duration = Duration::from_millis(1500);

/// After an answer to Codex: another approval overlay is up on `pane`.
/// Re-read every 100 ms until the answered overlay (`before`'s) is gone:
/// another overlay then is the next queued request (true); none, looked at
/// once more 150 ms later (a frame between the two), false. The answered
/// one still there after [`CODEX_REDRAW`]: false (Codex was slow; the tab is
/// discharged as before). Typically one or two reads (~100-250 ms: the
/// sidebar waits for it).
fn next_codex(tmux: &Tmux, pane: &str, before: &str) -> Option<CodexOverlay> {
    let old = read_codex(before).ok();
    let read = || match tmux.run(&["capture-pane", "-p", "-t", pane]) {
        Ok(o) if o.ok() => read_codex(&o.stdout).ok(),
        _ => None,
    };
    let t0 = std::time::Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(100));
        match read() {
            Some(o) if Some(&o) != old.as_ref() => return Some(o),
            Some(_) if t0.elapsed() < CODEX_REDRAW => {}
            Some(_) => return None,
            None => {
                std::thread::sleep(Duration::from_millis(150));
                return read().filter(|o| Some(o) != old.as_ref());
            }
        }
    }
}

/// The detail agent-tab-indicator.sh's DETAIL_JQ would write for a
/// PermissionRequest running `cmd` (`Bash <cmd>`: `"` `#` `%` dropped,
/// whitespace collapsed, cut at 80 with `…`), so [`codex_matches`] reads
/// it as that overlay's.
pub fn codex_run_detail(cmd: &str) -> String {
    let kept: String = cmd.chars().filter(|c| !matches!(c, '"' | '#' | '%')).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let d = format!("Bash {}", kept.split_whitespace().collect::<Vec<_>>().join(" "));
    if d.chars().count() <= 80 {
        return d;
    }
    let cut: String = d.chars().take(79).collect();
    format!("{}…", cut.trim_end_matches([' ', ';']))
}

/// A queued overlay came up after an answer: Codex fires no
/// PermissionRequest for it, so the window still names the answered one.
/// For a command, name this one (its detail as the hook would write it, a
/// new `@agent_since`): the card shows what is on screen, and its chips
/// answer it. Another kind keeps the old detail (its chips then refuse:
/// answer it in the tab). Best effort.
fn renew_codex(tmux: &Tmux, win: &str, ask: &CodexAsk) {
    let CodexAsk::Run(cmd) = ask else { return };
    let since = format!("{} needs-input", crate::text::now() as i64);
    let _ = tmux.run(&["set-option", "-w", "-t", win, "@agent_detail", &codex_run_detail(cmd), ";",
        "set-option", "-w", "-t", win, "@agent_since", &since]);
}

/// agent-tab-indicator.sh, installed (`agent-tab-indicator.sh`) or in the
/// chezmoi source (`executable_…`).
fn indicator(actions: &Actions) -> std::path::PathBuf {
    let installed = actions.scripts.join("agent-tab-indicator.sh");
    let source = actions.scripts.join("executable_agent-tab-indicator.sh");
    if !installed.exists() && source.exists() { source } else { installed }
}

/// The prompt was answered: discharge the window as the focus hook would
/// (`agent-tab-indicator.sh clear-current <win>`: needs-input → idle,
/// `@agent_pending` stamped, so the allowed tool's heartbeat re-arms
/// `running`). `run-shell` (waited for) gives it the server's `$TMUX`,
/// which it needs; the sidebar itself runs outside tmux. Best effort.
fn discharge(actions: &Actions, win: &str) {
    let line = format!("bash {} clear-current {}", sh_quote(&indicator(actions).to_string_lossy()), sh_quote(win));
    let _ = actions.tmux.run(&["run-shell", &line]);
}

/// notify.sh with `text` as a warning (to `client` when given): `$NOTIFY_SH`,
/// else the scripts directory's. Pointed at this server like agent-jump.sh
/// ([`Tmux::script_env`]); `#` doubled, notify.sh expands formats.
fn notify(tmux: &Tmux, actions: &Actions, client: Option<&str>, text: &str) {
    let script = std::env::var("NOTIFY_SH").ok().filter(|s| !s.is_empty())
        .map_or_else(|| actions.scripts.join("notify.sh"), std::path::PathBuf::from);
    let mut c = Command::new(script);
    if let Some(cl) = client {
        c.args(["-c", cl]);
    }
    c.args(["-k", "warn", "--", &text.replace('#', "##")]);
    tmux.script_env(&mut c);
    let _ = proc::run(c, None, Duration::from_secs(5));
}

/// The command line, parsed ([`Args::parse`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub win: String,
    pub verdict: Verdict,
    pub client: Option<String>,
    /// `--since`: the raw `@agent_since` the caller drew.
    pub since: Option<String>,
    /// `--detail`: the raw `@agent_detail` the caller drew.
    pub detail: Option<String>,
    /// `--nonce`: the `@agent_prompt_nonce` the caller read.
    pub nonce: Option<String>,
}

impl Args {
    /// `<window_id> allow|deny` plus `--client` / `--since` / `--detail` / `--nonce`,
    /// each with its value (the next argument, taken whatever it reads: a
    /// raw detail may start with `-`). None (usage, exit 2) for a flag
    /// without its value or given twice, any other `-…` argument, or not
    /// exactly two words: an older caller probes this to fall back.
    pub fn parse(args: &[String]) -> Option<Args> {
        let (mut client, mut since, mut detail, mut nonce) = (None, None, None, None);
        let mut words = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let slot = match a.as_str() {
                "--client" => &mut client,
                "--since" => &mut since,
                "--detail" => &mut detail,
                "--nonce" => &mut nonce,
                s if s.starts_with('-') => return None,
                _ => {
                    words.push(a.clone());
                    continue;
                }
            };
            if slot.replace(it.next()?.clone()).is_some() {
                return None;
            }
        }
        let [win, v] = <[String; 2]>::try_from(words).ok()?;
        Some(Args { win, verdict: Verdict::parse(&v)?, client, since, detail, nonce })
    }
}

/// The subcommand.
pub fn run(tmux: Tmux, args: &[String]) -> ExitCode {
    let Some(a) = Args::parse(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let client = a.client.clone();
    let seen = Seen { since: a.since.as_deref(), detail: a.detail.as_deref() };
    let actions = Actions::new(tmux.clone());
    match answer_nonce(&actions, &tmux.snapshot(), &a.win, a.verdict, None, seen, a.nonce.as_deref()) {
        Ok(m) => {
            println!("{m}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            let code = if matches!(e, Refused::Nonce(_)) { NONCE_EXIT } else { 1 };
            let m = e.words();
            eprintln!("agent-ui answer: {m}");
            notify(&tmux, &actions, client.as_deref(), &m);
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests;
