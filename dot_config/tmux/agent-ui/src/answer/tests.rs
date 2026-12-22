//! The dialog detector on real captures (`fixtures/`: Claude Code 2.1.306 in
//! a private tmux server, `capture-pane -p`, paths shortened) and synthetic
//! ones, the keys, and the window refusals.

use super::*;
use crate::tmux::tests::row;

const BASH: &str = include_str!("fixtures/perm_bash.txt");
const WRITE: &str = include_str!("fixtures/perm_write.txt");
const NARROW: &str = include_str!("fixtures/perm_narrow.txt");
const ASK: &str = include_str!("fixtures/ask.txt");
const ANSWERED: &str = include_str!("fixtures/answered.txt");
const DENIED: &str = include_str!("fixtures/denied.txt");
const CODEX_EXEC: &str = include_str!("fixtures/codex_exec.txt");
const CODEX_ANSWERED: &str = include_str!("fixtures/codex_answered.txt");
const CODEX_NARROW: &str = include_str!("fixtures/codex_narrow.txt");
const CODEX_DENIED: &str = include_str!("fixtures/codex_denied.txt");
// Captured live too: an apply_patch approval, and two parallel commands'
// approvals, the first shown, then the queued second in its place.
const CODEX_PATCH: &str = include_str!("fixtures/codex_patch.txt");
const CODEX_QUEUED_FIRST: &str = include_str!("fixtures/codex_queued_first.txt");
const CODEX_QUEUED_SECOND: &str = include_str!("fixtures/codex_queued_second.txt");
// From Codex 0.177.4's own snapshot tests (tui/src/bottom_pane/…/snapshots).
const CODEX_NETWORK: &str = include_str!("fixtures/codex_network.txt");
const CODEX_PERMISSIONS: &str = include_str!("fixtures/codex_permissions.txt");
const CODEX_THREAD: &str = include_str!("fixtures/codex_thread.txt");
const CODEX_QUESTION: &str = include_str!("fixtures/codex_question.txt");
const CODEX_QUESTION_CONFIRM: &str = include_str!("fixtures/codex_question_confirm.txt");

#[test]
fn claude_permission_dialogs_match() {
    assert_eq!(detect(BASH), Ok(Dialog { yes: 1, no: 4 }));
    assert_eq!(detect(WRITE), Ok(Dialog { yes: 1, no: 3 }));
    // A 50-column pane: options wrap onto indented lines.
    assert_eq!(detect(NARROW), Ok(Dialog { yes: 1, no: 4 }));
    // Older layouts: the No option's "(esc)" tail, a rounded box.
    let tell = "x\n Do you want to make this edit to a.rs?\n ❯ 1. Yes\n   2. Yes, and don't ask again this session\n   \
                3. No, and tell Claude what to do differently (esc)\n";
    assert_eq!(detect(tell), Ok(Dialog { yes: 1, no: 3 }));
    let boxed = "│ Do you want to proceed?                │\n│ ❯ 1. Yes                               │\n\
                 │   2. No, and tell Claude what to do    │\n";
    assert_eq!(detect(boxed), Ok(Dialog { yes: 1, no: 2 }));
}

#[test]
fn questions_and_quiet_screens_do_not() {
    // AskUserQuestion asking the very same words, with Yes / No options.
    assert_eq!(detect(ASK), Err(Refusal::Question));
    // The prompt answered (allowed, then denied): the input box is back.
    assert_eq!(detect(ANSWERED), Err(Refusal::NoDialog));
    assert_eq!(detect(DENIED), Err(Refusal::NoDialog));
    assert_eq!(detect(""), Err(Refusal::NoDialog));
    // A plain prompt whose last reply asked in prose.
    let prose = "⏺ Do you want to proceed with the refactor?\n\n────\n❯ \n────\n  ⏸ manual mode on\n";
    assert_eq!(detect(prose), Err(Refusal::NoDialog));
}

#[test]
fn unknown_layouts_are_refused() {
    // The dialog is still in the scrollback but the input box is under it.
    let under = format!("{BASH}\n────\n❯ \n────\n");
    assert_eq!(detect(&under), Err(Refusal::Unknown));
    // No plain Yes (only the persistent one): never pick it.
    let always = " Do you want to proceed?\n ❯ 1. Yes, and don't ask again\n   2. No\n";
    assert_eq!(detect(always), Err(Refusal::Unknown));
    // No last option is not a No; options out of order.
    let no_no = " Do you want to proceed?\n ❯ 1. Yes\n   2. Maybe\n";
    assert_eq!(detect(no_no), Err(Refusal::Unknown));
    let order = " Do you want to proceed?\n ❯ 1. Yes\n   3. No\n";
    assert_eq!(detect(order), Err(Refusal::Unknown));
    // A question with no options under it.
    assert_eq!(detect(" Do you want to proceed?\n\n"), Err(Refusal::NoDialog));
}

#[test]
fn keys_for_each_verdict() {
    let d = Dialog { yes: 1, no: 4 };
    assert_eq!(keys(d, Verdict::Allow), ["1"]);
    assert_eq!(keys(d, Verdict::Deny), ["Escape"]);
    assert_eq!(keys(Dialog { yes: 2, no: 3 }, Verdict::Allow), ["2"]);
    assert_eq!((Verdict::parse("allow"), Verdict::parse("deny"), Verdict::parse("yes")),
        (Some(Verdict::Allow), Some(Verdict::Deny), None));
}

/// OpenCode, Grok, Copilot, agy, an unknown kind and a non-perm detail are refused before
/// any pane is read; a gone window too. A Codex permission gate gets as far
/// as its (absent) pane, as Claude's does. (The server does not exist, so a
/// window that passed would fail at its pane, never send.)
#[test]
fn windows_refused_up_front() {
    let snap = Snapshot::parse(&[
        row("main", 1, "@1", &[("state", "needs-input"), ("kind", "codex"), ("detail_kind", "perm"), ("summary", "Cx")]),
        row("main", 2, "@2", &[("state", "needs-input"), ("kind", "claude"), ("detail_kind", "ask"), ("summary", "Asks")]),
        row("main", 3, "@3", &[("state", "needs-input"), ("kind", "opencode"), ("detail_kind", "perm"), ("summary", "Oc")]),
        row("main", 4, "@4", &[("state", "needs-input"), ("kind", "claude"), ("detail_kind", "perm"), ("summary", "Ok")]),
        row("main", 5, "@5", &[("state", "needs-input"), ("kind", "grok"), ("detail_kind", "perm"), ("summary", "Gk")]),
        row("main", 6, "@6", &[("state", "needs-input"), ("kind", "copilot"), ("detail_kind", "perm"), ("summary", "Cp")]),
        row("main", 7, "@7", &[("state", "needs-input"), ("kind", "agy"), ("detail_kind", "perm"), ("summary", "Ag")]),
    ].join("\n"));
    let a = Actions::new(Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-answer-none-{}", std::process::id())))));
    assert_eq!(answer(&a, &snap, "@1", Verdict::Allow, None), Err(PANE_GONE.into()));
    assert_eq!(answer(&a, &snap, "@2", Verdict::Allow, None), Err("Asks: no permission prompt pending".into()));
    assert_eq!(answer(&a, &snap, "@3", Verdict::Deny, None), Err("Oc: not a Claude or Codex agent".into()));
    assert_eq!(answer(&a, &snap, "@5", Verdict::Allow, None), Err("Gk: answer Grok prompts in its tab".into()));
    assert_eq!(answer(&a, &snap, "@6", Verdict::Allow, None), Err("Cp: answer Copilot prompts in its tab".into()));
    assert_eq!(answer(&a, &snap, "@7", Verdict::Deny, None), Err("Ag: answer Antigravity prompts in its tab".into()));
    assert_eq!(answer(&a, &snap, "@9", Verdict::Deny, None), Err(PANE_GONE.into()));
    assert_eq!(answer(&a, &snap, "@4", Verdict::Allow, None), Err(PANE_GONE.into()));
}

/// A click or key names the prompt it saw; when the window's prompt is
/// another one by now (a new `@agent_since`, another detail) nothing runs.
#[test]
fn another_prompt_is_refused() {
    let snap = Snapshot::parse(&row("main", 1, "@1", &[("state", "needs-input"), ("kind", "claude"),
        ("detail_kind", "perm"), ("summary", "P"), ("detail", "Bash  ls\x01"), ("since", "500 needs-input")]));
    let a = Actions::new(Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-answer-none2-{}", std::process::id())))));
    let ag = Agent::from_window(&snap.windows[0], false, None, 600.0);
    let key = prompt_key(&ag);
    assert_eq!(key, format!("500 {}", crate::text::sanitize("Bash  ls\x01")));
    // The prompt the card showed: it gets as far as the (absent) pane.
    assert_eq!(answer(&a, &snap, "@1", Verdict::Allow, Some(&key)), Err(PANE_GONE.into()));
    for stale in ["499 Bash ls", "500 Bash cat", ""] {
        assert_eq!(answer(&a, &snap, "@1", Verdict::Allow, Some(stale)), Err("P: that prompt changed · look again".into()), "{stale}");
    }
}

/// `--since`: the first word, numerically when both are numbers.
#[test]
fn since_normalised() {
    assert!(same_since("1700000000 needs-input", "1700000000"));
    assert!(same_since("  1700000000\tneeds-input ", "1700000000 idle"));
    assert!(same_since("1700000000", "1700000000.0"));
    assert!(same_since("+500", "500") && same_since("5e2", "500"));
    assert!(same_since("", "") && same_since("abc x", "abc y"));
    assert!(!same_since("1700000000 needs-input", "1700000001 needs-input"));
    assert!(!same_since("500", "") && !same_since("", "500"));
    assert!(!same_since("abc", "abd") && !same_since("500", "500x"));
    // Not finite floats: text.
    assert!(same_since("nan", "nan") && !same_since("inf", "infinity"));
}

/// `--detail`: the sidebar's sanitize (controls → spaces), trimmed; inner
/// runs of spaces still count.
#[test]
fn detail_normalised() {
    assert!(same_detail("Bash  ls\x01", "Bash  ls"));
    assert!(same_detail(" Bash ls\n", "Bash ls"));
    assert!(same_detail("a\tb", "a b"));
    let nasty = "Bash a,b {x} }y \"q\" 'q' $(id) ${HOME} #{pane_id} #(id) ;x";
    assert!(same_detail(nasty, &format!("{nasty}  ")));
    assert!(!same_detail("Bash  ls", "Bash ls"));
    assert!(!same_detail(nasty, &nasty.replace('#', "##")));
    assert!(!same_detail("", "x"));
}

/// The command line: flags anywhere, each with its value (whatever it
/// reads); anything else is usage (exit 2), which old CuaNotch falls back on.
#[test]
fn command_line() {
    let p = |a: &[&str]| Args::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(p(&["@3", "allow"]), Some(Args { win: "@3".into(), verdict: Verdict::Allow, client: None, since: None, detail: None, nonce: None }));
    assert_eq!(p(&["--since", "500 needs-input", "@3", "--detail", "-rf {x}; $y", "deny", "--client", "/dev/ttys004"]),
        Some(Args { win: "@3".into(), verdict: Verdict::Deny, client: Some("/dev/ttys004".into()),
            since: Some("500 needs-input".into()), detail: Some("-rf {x}; $y".into()), nonce: None }));
    assert_eq!(p(&["@3", "allow", "--nonce", "00ff"]).and_then(|a| a.nonce).as_deref(), Some("00ff"));
    // Empty values are values.
    assert_eq!(p(&["@3", "allow", "--since", "", "--detail", ""]).map(|a| (a.since, a.detail)),
        Some((Some(String::new()), Some(String::new()))));
    for bad in [
        &["@3", "allow", "--since"][..],
        &["@3", "allow", "--detail"],
        &["@3", "allow", "--client"],
        &["@3", "allow", "--nonce"],
        &["@3", "allow", "--nonce", "a", "--nonce", "a"],
        &["@3", "allow", "--bogus", "x"],
        &["@3", "allow", "--since=5"],
        &["@3", "allow", "-x"],
        &["@3", "allow", "--since", "1", "--since", "1"],
        &["@3", "maybe"],
        &["@3"],
        &["@3", "allow", "extra"],
        &[],
    ] {
        assert_eq!(p(bad), None, "{bad:?}");
    }
}

/// What is no nonce is never planned, whoever calls; tmux not answering the
/// nonce's read is not "another prompt" (exit 1, not [`NONCE_EXIT`]).
#[test]
fn a_nonce_that_cannot_be_checked() {
    let st = PaneState { cursor_y: 1, history: 0, in_mode: false, mode: String::new(), sync: false };
    let asked = Asked { since: "500 needs-input", detail: "Bash ls" };
    let go = |n: &str| plan_nonce(&st, Dialog { yes: 1, no: 3 }, Verdict::Allow, "%7", asked, Some(n));
    assert!(go("0123456789abcdef").is_ok());
    for bad in ["", " ", "a b", "a*", "a}", "#{pane_id}", "a'b", "a\n", &"a".repeat(65)] {
        assert_eq!(go(bad), Err("can't pin down its prompt"), "{bad:?}");
    }
    let snap = Snapshot::parse(&row("main", 1, "@1", &[("state", "needs-input"), ("kind", "claude"),
        ("detail_kind", "perm"), ("summary", "P"), ("detail", "Bash ls"), ("since", "500 needs-input")]));
    let a = Actions::new(Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-answer-none4-{}", std::process::id())))));
    let go = |n: &str| answer_nonce(&a, &snap, "@1", Verdict::Allow, None, Seen::NONE, Some(n));
    assert_eq!(go("0123456789abcdef"), Err(Refused::Other("P: can't read which prompt is up".into())));
    assert_eq!(go(""), Err(Refused::Nonce("P: not the prompt you answered · look again".into())));
}

/// `--since` / `--detail` against the snapshot row, before any pane is
/// read: a match gets as far as the (absent) pane, a mismatch is refused.
#[test]
fn seen_prompt_is_checked() {
    let snap = Snapshot::parse(&row("main", 1, "@1", &[("state", "needs-input"), ("kind", "claude"),
        ("detail_kind", "perm"), ("summary", "P"), ("detail", "Bash  ls\x01"), ("since", "500 needs-input")]));
    let a = Actions::new(Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-answer-none3-{}", std::process::id())))));
    let go = |since: Option<&str>, detail: Option<&str>| answer_seen(&a, &snap, "@1", Verdict::Allow, None, Seen { since, detail });
    for (s, d) in [(None, None), (Some("500 needs-input"), None), (Some("500"), Some("Bash  ls ")), (None, Some("Bash  ls\x01"))] {
        assert_eq!(go(s, d), Err(PANE_GONE.into()), "{s:?} {d:?}");
    }
    for (s, d) in [(Some("499 needs-input"), None), (Some(""), None), (None, Some("Bash ls")), (Some("500"), Some("Bash  cat"))] {
        assert_eq!(go(s, d), Err("P: that prompt changed · look again".into()), "{s:?} {d:?}");
    }
    // The same prompt, answered meanwhile: the window's own refusal.
    let idle = Snapshot::parse(&row("main", 1, "@1", &[("state", "idle"), ("kind", "claude"), ("detail_kind", "perm"),
        ("summary", "P"), ("detail", "Bash ls"), ("since", "500 idle")]));
    assert_eq!(answer_seen(&a, &idle, "@1", Verdict::Allow, None, Seen { since: Some("500 needs-input"), detail: Some("Bash ls") }),
        Err("P: no permission prompt pending".into()));
    // The prompt turned into a question (same since, a new detail): changed,
    // checked before the window's refusal (not "no permission prompt").
    let ask = Snapshot::parse(&row("main", 1, "@1", &[("state", "needs-input"), ("kind", "claude"), ("detail_kind", "ask"),
        ("summary", "P"), ("detail", "Which deck?"), ("since", "500 needs-input")]));
    assert_eq!(answer_seen(&a, &ask, "@1", Verdict::Allow, None, Seen { since: Some("500 needs-input"), detail: Some("Bash ls") }),
        Err("P: that prompt changed · look again".into()));
    assert_eq!(answer_seen(&a, &ask, "@1", Verdict::Allow, None, Seen::NONE), Err("P: no permission prompt pending".into()));
}

/// The select's `❯` must be on the plain Yes: anywhere else (an editable
/// "don't ask again" row, No) a digit could land in a text field.
#[test]
fn pointer_must_be_on_yes() {
    let moved = BASH.replace(" ❯ 1. Yes", "   1. Yes").replace("   2. Yes, and always", " ❯ 2. Yes, and always");
    assert_eq!(detect(&moved), Err(Refusal::Pointer));
    let none = BASH.replace(" ❯ 1. Yes", "   1. Yes");
    assert_eq!(detect(&none), Err(Refusal::Pointer));
    let on_no = BASH.replace(" ❯ 1. Yes", "   1. Yes").replace("   4. No", " ❯ 4. No");
    assert_eq!(detect(&on_no), Err(Refusal::Pointer));
}

/// A target is settled once it has sat at a cell SETTLE, whatever redraws
/// came between; another target there (or none) starts that cell over.
#[test]
fn clicks_settle_per_target_and_cell() {
    let t0 = std::time::Instant::now() - Duration::from_secs(10);
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut a = Arrivals::default();
    a.update([((1, 1), 'a'), ((2, 1), 'a')], at(0));
    // Redrawn every 125 ms with the same target: the clock keeps running.
    for k in 1..=3 {
        a.update([((1, 1), 'a'), ((2, 1), 'a')], at(125 * k));
    }
    assert!(!a.settled((1, 1), &'a', at(399)));
    assert!(a.settled((1, 1), &'a', at(400)));
    assert!(!a.settled((1, 1), &'b', at(900)));
    assert!(!a.settled((5, 5), &'a', at(900)));
    // Another target takes the cell at 500: its own clock.
    a.update([((1, 1), 'b'), ((2, 1), 'a')], at(500));
    assert!(!a.settled((1, 1), &'b', at(800)) && a.settled((1, 1), &'b', at(900)));
    assert!(a.settled((2, 1), &'a', at(800)));
    // Gone for a frame: starts over when it comes back.
    a.update([((1, 1), 'b')], at(1000));
    a.update([((1, 1), 'b'), ((2, 1), 'a')], at(1100));
    assert!(!a.settled((2, 1), &'a', at(1300)));
}

#[test]
fn format_literals() {
    assert_eq!(fmt_literal("Bash a,b {x} }y ~/#").as_deref(), Some("Bash a#,b {x#} #}y ~/##"));
    assert_eq!(fmt_literal(""), Some(String::new()));
    assert_eq!(fmt_literal("a\nb"), None);
}

/// The state rides with the capture; the send is one `if-shell -F` on that
/// same state, copy / view mode cancelled inside it, other modes and
/// synchronized panes refused.
#[test]
fn one_guarded_send() {
    assert_eq!(PaneState::parse("12,340,0,,0\n"), Some(PaneState { cursor_y: 12, history: 340, in_mode: false, mode: "".into(), sync: false }));
    assert_eq!(PaneState::parse("3,0,1,copy-mode,1"), Some(PaneState { cursor_y: 3, history: 0, in_mode: true, mode: "copy-mode".into(), sync: true }));
    assert_eq!(PaneState::parse("x,0,0,,0"), None);
    assert_eq!(PaneState::parse("1,2,0"), None);
    let d = Dialog { yes: 1, no: 4 };
    let st = PaneState::parse("12,340,0,,0").unwrap();
    let asked = Asked { since: "1792597119 needs-input", detail: "Bash a,b}" };
    let cond = "#{&&:#{==:#{cursor_y},12},#{&&:#{==:#{history_size},340},#{&&:#{==:#{pane_in_mode},0},\
                #{&&:#{==:#{synchronize-panes},0},#{&&:#{==:#{@agent_since},1792597119 needs-input},\
                #{==:#{@agent_detail},Bash a#,b#}}}}}}}";
    assert_eq!(plan(&st, d, Verdict::Allow, "%7", asked).unwrap(),
        ["if-shell", "-F", "-t", "%7", cond, "send-keys -t %7 1 ; display-message -p sent", "display-message -p changed"]);
    assert_eq!(plan(&st, d, Verdict::Deny, "%7", asked).unwrap()[5], "send-keys -t %7 Escape ; display-message -p sent");
    let copy = PaneState { in_mode: true, mode: "copy-mode".into(), ..st.clone() };
    let p = plan(&copy, d, Verdict::Allow, "%7", asked).unwrap();
    assert!(p[4].contains("#{==:#{pane_in_mode},1}"), "{}", p[4]);
    assert_eq!(p[5], "send-keys -X -t %7 cancel ; send-keys -t %7 1 ; display-message -p sent");
    assert!(plan(&PaneState { mode: "view-mode".into(), ..copy.clone() }, d, Verdict::Deny, "%7", asked).is_ok());
    assert_eq!(plan(&PaneState { mode: "tree-mode".into(), ..copy }, d, Verdict::Allow, "%7", asked), Err("its pane is in a tmux mode"));
    assert_eq!(plan(&PaneState { sync: true, ..st.clone() }, d, Verdict::Allow, "%7", asked), Err("its window has synchronize-panes on"));
    assert_eq!(plan(&st, d, Verdict::Allow, "%7", Asked { detail: "a\nb", ..asked }), Err("can't pin down its prompt"));
}

#[test]
fn answerable_cards() {
    let agent = |set: &[(&str, &str)]| Agent::from_window(&Window::parse(&row("main", 1, "@1", set)).unwrap(), false, None, 0.0);
    assert!(answerable(&agent(&[("state", "needs-input"), ("kind", "claude"), ("detail_kind", "perm")])));
    // Focused (idle + a fresh @agent_pending, stamped when Mack looks at
    // the tab, not when he answers): the library's `dialog` still holds,
    // the prompt is usually on screen: answerable (the pane read decides).
    let fresh = (crate::status::now() - 30).to_string();
    assert!(answerable(&agent(&[("state", "idle"), ("pending", &fresh), ("kind", "claude"), ("detail_kind", "perm")])));
    // An ask the agent raised itself (agent-needs-you): no dialog on screen.
    assert!(!answerable(&agent(&[("state", "needs-input"), ("ask_bg", "1"), ("kind", "claude"), ("detail_kind", "perm")])));
    // Idle (no fresh stamp), a question; Codex is answered as Claude is.
    assert!(!answerable(&agent(&[("state", "idle"), ("kind", "claude"), ("detail_kind", "perm")])));
    assert!(!answerable(&agent(&[("state", "needs-input"), ("kind", "claude"), ("detail_kind", "ask")])));
    assert!(answerable(&agent(&[("state", "needs-input"), ("kind", "codex"), ("detail_kind", "perm")])));
    assert!(!answerable(&agent(&[("state", "needs-input"), ("kind", "opencode"), ("detail_kind", "perm")])));
}

/// Codex 0.177.4's approval overlay, captured live on a private server
/// (`fixtures/codex_*.txt`), and the layouts its own snapshot tests draw.
#[test]
fn codex_approval_overlays_match() {
    let run = |c: &str| CodexAsk::Run(c.into());
    assert_eq!(read_codex(CODEX_EXEC), Ok(CodexOverlay { dialog: Dialog { yes: 1, no: 3 }, ask: run("touch hello.txt") }));
    // A 44-column pane: the headline, the reason, rows and the footer wrap.
    assert_eq!(read_codex(CODEX_NARROW), Ok(CodexOverlay { dialog: Dialog { yes: 1, no: 3 }, ask: run("touch bye.txt") }));
    // Network access: "Yes, just this once" is the single-use yes.
    assert_eq!(read_codex(CODEX_NETWORK),
        Ok(CodexOverlay { dialog: Dialog { yes: 1, no: 4 }, ask: CodexAsk::Network("example.com".into()) }));
    // Permissions: "for this turn" is single-use, the session one is not.
    assert_eq!(read_codex(CODEX_PERMISSIONS),
        Ok(CodexOverlay { dialog: Dialog { yes: 1, no: 4 }, ask: CodexAsk::Permissions("need workspace access".into()) }));
    // A subagent's gate on its parent's tab: a Thread line, a longer footer
    // (wrapped too).
    assert_eq!(read_codex(CODEX_THREAD), Ok(CodexOverlay { dialog: Dialog { yes: 1, no: 2 }, ask: run("echo hi") }));
    let wrapped = CODEX_THREAD.replace("cancel or o to open thread", "cancel or o\n  to open thread");
    assert_eq!(read_codex(&wrapped).map(|o| o.dialog), Ok(Dialog { yes: 1, no: 2 }));
    // Edits: the destinations.
    let edits = "  Would you like to make the following edits?\n\n  Description: Apply proposed file edits\n  \
                 Destination: /tmp/w/notes.txt\n  Destination: /tmp/w/very/long/\n  path.rs\n\n\n› 1. Yes, proceed (y)\n  \
                 2. Yes, and don't ask again for these files (a)\n  3. No, and tell Codex what to do differently (esc)\n\n  \
                 Press enter to confirm or esc to cancel\n";
    assert_eq!(read_codex(edits).map(|o| o.ask), Ok(CodexAsk::Edits(vec!["/tmp/w/notes.txt".into(), "/tmp/w/very/long/ path.rs".into()])));
    // A multi-line command: its lines joined.
    let multi = CODEX_EXEC.replace("  $ touch hello.txt\n", "  $ printf a &&\n    touch hello.txt\n");
    assert_eq!(read_codex(&multi).map(|o| o.ask), Ok(run("printf a && touch hello.txt")));
    // The pointer moved off Yes: Codex takes the digit as the pick anyway.
    let moved = CODEX_EXEC.replace("› 1. Yes, proceed", "  1. Yes, proceed").replace("  3. No,", "› 3. No,");
    assert_eq!(detect_codex(&moved), Ok(Dialog { yes: 1, no: 3 }));
}

#[test]
fn codex_screens_without_an_overlay_do_not() {
    // Answered or denied: the composer is back.
    assert_eq!(detect_codex(CODEX_ANSWERED), Err(Refusal::NoDialog));
    assert_eq!(detect_codex(CODEX_DENIED), Err(Refusal::NoDialog));
    assert_eq!(detect_codex(""), Err(Refusal::NoDialog));
    // Claude's dialog is not Codex's, nor the other way round.
    assert_eq!(detect_codex(BASH), Err(Refusal::NoDialog));
    assert_eq!(detect(CODEX_EXEC), Err(Refusal::NoDialog));
    // request_user_input's picker and its confirmation: questions.
    assert_eq!(detect_codex(CODEX_QUESTION), Err(Refusal::Question));
    assert_eq!(detect_codex(CODEX_QUESTION_CONFIRM), Err(Refusal::Question));
    // detect_for picks by kind (Codex: against the window's detail).
    assert_eq!(detect_for("codex", CODEX_EXEC, "Bash touch hello.txt"), Ok(Dialog { yes: 1, no: 3 }));
    assert_eq!(detect_for("claude", CODEX_EXEC, "Bash touch hello.txt"), Err(Refusal::NoDialog));
    assert_eq!(detect_for("claude", BASH, "anything"), Ok(Dialog { yes: 1, no: 4 }));
}

#[test]
fn codex_unknown_overlays_are_refused() {
    // Something under the footer (the overlay is not the last thing drawn).
    let under = format!("{CODEX_EXEC}\n› \n");
    assert_eq!(detect_codex(&under), Err(Refusal::Unknown));
    let head = "  Would you like to run the following command?\n\n  $ ls\n\n";
    // Only the persistent yes: never pick it.
    let always = format!("{head}› 1. Yes, and don't ask again for this command in this session (a)\n  \
                  2. No, and tell Codex what to do differently (esc)\n\n  Press enter to confirm or esc to cancel\n");
    assert_eq!(detect_codex(&always), Err(Refusal::Unknown));
    // An MCP elicitation form (Accept / Decline / Cancel): not a permission.
    let form = "  Codex cannot display this form from test-server.\n\n  Server: test-server\n\n› 1. Accept without optional fields (y)\n  \
                2. Decline and continue (n)\n  3. Cancel this request (esc)\n\n  Press enter to confirm or esc to cancel\n";
    assert_eq!(detect_codex(form), Err(Refusal::Unknown));
    // Rows out of order; a last row that is not a No; a single row.
    let order = format!("{head}› 1. Yes, proceed (y)\n  3. No, and tell Codex what to do differently (esc)\n\n  Press enter to confirm or esc to cancel\n");
    assert_eq!(detect_codex(&order), Err(Refusal::Unknown));
    let maybe = format!("{head}› 1. Yes, proceed (y)\n  2. Maybe (m)\n\n  Press enter to confirm or esc to cancel\n");
    assert_eq!(detect_codex(&maybe), Err(Refusal::Unknown));
    let one = format!("{head}› 1. Yes, proceed (y)\n\n  Press enter to confirm or esc to cancel\n");
    assert_eq!(detect_codex(&one), Err(Refusal::Unknown));
    // A footer with no rows over it.
    assert_eq!(detect_codex("  hi\n\n  Press enter to confirm or esc to cancel\n"), Err(Refusal::Unknown));
    // NO HEADLINE: a list with the footer and yes / no rows that is not one
    // of Codex's approvals, or one clipped so its headline scrolled off.
    let bare = "› 1. Yes, proceed (y)\n  2. No, and tell Codex what to do differently (esc)\n\n  Press enter to confirm or esc to cancel\n";
    assert_eq!(detect_codex(bare), Err(Refusal::Unknown));
    let clipped = "  [… 43 lines] ⌃g view all\n› 1. Yes, proceed (y)\n  2. No, and tell Codex what to do\n     differently (esc)\n  \
                   Press enter to confirm or esc to\n  cancel\n";
    assert_eq!(detect_codex(clipped), Err(Refusal::Unknown));
    // Another popup's headline text above, another footer between.
    let stale = format!("  Would you like to run the following command?\n\n  Press enter to confirm or esc to cancel\n\n{bare}");
    assert_eq!(detect_codex(&stale), Err(Refusal::Unknown));
    // A run overlay without its `$ ` command (clipped header): unreadable.
    let nocmd = format!("  Would you like to run the following command?\n\n  Reason: x\n\n{bare}");
    assert_eq!(detect_codex(&nocmd), Err(Refusal::Unknown));
    // Another footer word ("go back" is request_user_input's).
    let other = bare.replace("esc to cancel", "esc to dismiss");
    assert_eq!(detect_codex(&format!("{head}{other}")), Err(Refusal::Unknown));
}

/// Allow / deny goes to the overlay only when it asks what the card shows:
/// the window's `@agent_detail` (the latest PermissionRequest; Codex queues
/// the rest behind the one on screen).
#[test]
fn codex_overlay_must_be_the_cards_prompt() {
    let run = |c: &str| CodexAsk::Run(c.into());
    // Run: `Bash <command>`, whole or cut at 80 (`…`): the start then.
    assert!(codex_matches(&run("touch hello.txt"), "Bash touch hello.txt"));
    assert!(codex_matches(&run("touch hello.txt"), "  Bash  touch hello.txt "));
    assert!(!codex_matches(&run("touch hello.txt"), "Bash touch bye.txt"));
    assert!(!codex_matches(&run("touch hello.txt"), "Bash touch hello.txt && rm -rf x"));
    assert!(!codex_matches(&run("touch hello.txt && rm -rf x"), "Bash touch hello.txt"));
    assert!(codex_matches(&run("touch hello.txt && rm -rf x"), "Bash touch hello.txt &…"));
    assert!(!codex_matches(&run("touch other.txt && rm -rf x"), "Bash touch hello.txt &…"));
    // What DETAIL_JQ drops (`"` `#` `%`) and a wrapped line's spaces.
    assert!(codex_matches(&run("echo \"a#b%c\"  |  wc"), "Bash echo abc | wc"));
    // Another tool's detail, an empty one, a Claude-style one.
    assert!(!codex_matches(&run("ls"), "apply_patch ls"));
    assert!(!codex_matches(&run("ls"), ""));
    assert!(!codex_matches(&run("ls"), "Bash "));
    // Network: the command named the host.
    let net = CodexAsk::Network("example.com".into());
    assert!(codex_matches(&net, "Bash curl -s https://example.com/x"));
    assert!(!codex_matches(&net, "Bash curl -s https://other.org/x"));
    assert!(!codex_matches(&CodexAsk::Network(String::new()), "Bash curl x"));
    // Edits: the patch's first file among the destinations.
    let edits = CodexAsk::Edits(vec!["/tmp/w/notes.txt".into(), "/tmp/w/src/lib.rs".into()]);
    assert!(codex_matches(&edits, "apply_patch *** Begin Patch *** Add File: notes.txt +hi *** End Patch"));
    assert!(codex_matches(&edits, "apply_patch *** Begin Patch *** Update File: src/lib.rs @@ -1 +1 @@"));
    assert!(codex_matches(&edits, "apply_patch *** Begin Patch *** Update File: /tmp/w/src/li…"));
    assert!(!codex_matches(&edits, "apply_patch *** Begin Patch *** Add File: other.txt +hi *** End Patch"));
    assert!(!codex_matches(&edits, "apply_patch *** Begin Patch *** Add File: tes.txt"));
    assert!(!codex_matches(&edits, "apply_patch *** Begin Pa…"));
    assert!(!codex_matches(&edits, "Bash notes.txt"));
    // Permissions: the reason.
    let perms = CodexAsk::Permissions("need workspace access".into());
    assert!(codex_matches(&perms, "request_permissions need workspace access"));
    assert!(!codex_matches(&perms, "request_permissions need network"));
    assert!(!codex_matches(&perms, "request_permissions"));
    assert!(codex_matches(&CodexAsk::Permissions(String::new()), "request_permissions"));
    // Stdin: never.
    assert!(!codex_matches(&CodexAsk::Stdin, "write_stdin y"));
    // detect_for: a queued request's detail on another overlay is refused.
    assert_eq!(detect_for("codex", CODEX_EXEC, "Bash rm -rf build"), Err(Refusal::Mismatch));
    assert_eq!(detect_for("codex", CODEX_NETWORK, "Bash curl example.com"), Ok(Dialog { yes: 1, no: 4 }));
    assert_eq!(detect_for("codex", CODEX_PERMISSIONS, "request_permissions need workspace access"), Ok(Dialog { yes: 1, no: 4 }));
    assert_eq!(Refusal::Mismatch.words(), "its screen shows another prompt · answer it in its tab");
}

/// The live captures: an apply_patch approval (its detail, as the hook
/// wrote it, was cut inside the path), and Codex's queue of two parallel
/// commands: the window kept the first's detail when the second came up.
#[test]
fn codex_live_patch_and_queue() {
    assert_eq!(read_codex(CODEX_PATCH),
        Ok(CodexOverlay { dialog: Dialog { yes: 1, no: 3 }, ask: CodexAsk::Edits(vec!["/tmp/w/notes.txt".into()]) }));
    assert_eq!(detect_for("codex", CODEX_PATCH, "apply_patch *** Begin Patch *** Add File: /tmp/w/no…"), Ok(Dialog { yes: 1, no: 3 }));
    assert_eq!(detect_for("codex", CODEX_PATCH, "apply_patch *** Begin Patch *** Add File: notes.txt +hi *** End Patch"),
        Ok(Dialog { yes: 1, no: 3 }));
    assert_eq!(detect_for("codex", CODEX_PATCH, "apply_patch *** Begin Patch *** Add File: /tmp/w/other.txt"), Err(Refusal::Mismatch));
    assert_eq!(read_codex(CODEX_QUEUED_FIRST).map(|o| o.ask), Ok(CodexAsk::Run("touch q1.txt".into())));
    assert_eq!(read_codex(CODEX_QUEUED_SECOND).map(|o| o.ask), Ok(CodexAsk::Run("touch q2.txt".into())));
    assert_eq!(detect_for("codex", CODEX_QUEUED_FIRST, "Bash touch q1.txt"), Ok(Dialog { yes: 1, no: 3 }));
    // The second on screen, the window still naming the first: refused.
    assert_eq!(detect_for("codex", CODEX_QUEUED_SECOND, "Bash touch q1.txt"), Err(Refusal::Mismatch));
    // Renamed for the one on screen ([`codex_run_detail`]): answerable.
    assert_eq!(detect_for("codex", CODEX_QUEUED_SECOND, &codex_run_detail("touch q2.txt")), Ok(Dialog { yes: 1, no: 3 }));
}

/// DETAIL_JQ's shape for a command: `Bash <cmd>`, whitespace collapsed,
/// `"` `#` `%` dropped, cut at 80 with `…` (trailing ` ;` off first).
#[test]
fn codex_run_details_read_as_the_hooks() {
    assert_eq!(codex_run_detail("touch  q2.txt\n"), "Bash touch q2.txt");
    assert_eq!(codex_run_detail("echo \"#1\" 50%"), "Bash echo 1 50");
    let long = format!("echo {}; ls", "a".repeat(100));
    let d = codex_run_detail(&long);
    assert_eq!(d.chars().count(), 80);
    assert!(d.ends_with('…'));
    assert!(codex_matches(&CodexAsk::Run(long.clone()), &d));
    let semi = format!("{}; {}", "b".repeat(72), "c".repeat(20));
    assert_eq!(codex_run_detail(&semi), format!("Bash {}…", "b".repeat(72)));
}

/// The plan for a Codex overlay: the yes row's digit, or Escape, guarded the same way.
#[test]
fn codex_keys() {
    let d = detect_codex(CODEX_EXEC).unwrap();
    assert_eq!(keys(d, Verdict::Allow), ["1"]);
    assert_eq!(keys(d, Verdict::Deny), ["Escape"]);
}

/// A Codex card with its permission prompt up offers allow / deny; an ask
/// or another harness does not.
#[test]
fn codex_cards_are_answerable() {
    let mk = |kind: &str, dk: &str| {
        let mut w = crate::tmux::Window::parse(&row("main", 1, "@1", &[("state", "needs-input"), ("kind", kind), ("detail_kind", dk)])).unwrap();
        w.kind = kind.into();
        let mut a = Agent::from_window(&w, false, None, 600.0);
        a.prompt_up = true;
        a
    };
    assert!(answerable(&mk("codex", "perm")));
    assert!(answerable(&mk("claude", "perm")));
    assert!(!answerable(&mk("codex", "ask")));
    for k in ["opencode", "grok", "copilot", "agy", ""] {
        assert!(!answerable(&mk(k, "perm")), "{k}");
    }
    let mut a = mk("codex", "perm");
    a.prompt_up = false;
    assert!(!answerable(&a));
}
