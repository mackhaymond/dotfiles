//! An agent's PROJECT (the `proj/` of its summary) leads its card's second
//! line, never its title line: `agent-ui › Edit layout.rs`, `tmux · Which
//! deck?`; the title gets the whole first line. No project (a bare `~/`, no
//! slash): the second line as it always was. Short of room the words clip
//! first; the project keeps its short form ([`PROJECT_MIN`]).

use super::*;
// (Titles clipped on their row: these test the card's other parts.)
use super::clipped as layout;

/// The row under the first row holding `needle` (a card's second line).
fn under(t: &[String], needle: &str) -> (usize, String) {
    let i = t.iter().position(|l| l.contains(needle)).unwrap_or_else(|| panic!("{needle}: {t:#?}"));
    (i, t[i + 1].clone())
}

fn proj_day() -> ViewModel {
    lettered(view(
        vec![
            a("main", 1, "running", "agent-ui/Tmux Agent Sidebar").with("detail_kind", "run").with("detail", "Edit layout.rs"),
            a("main", 2, "running", "tmux-pty-mcp/Pty bug sweep"),
            a("main", 3, "idle", "~/Lost suit jacket").with("detail_kind", "done").with("detail", "Found it"),
            a("main", 4, "idle", "Plain title").with("detail_kind", "done").with("detail", "Old news"),
            a("main", 5, "paused", "cua-notch/Island resize spring"),
            a("main", 6, "needs-input", "tmux/Kua Yu focus timing").with("detail_kind", "ask").with("detail", "Which deck?"),
        ],
        Some("@9"),
    ))
}

/// A card with a project and words: the title alone on line one; the
/// project, then the words, on line two (a space before a `›` mark, else a
/// faint ` · `).
#[test]
fn the_project_leads_the_second_line() {
    let v = proj_day();
    let f = layout(&v, 60, 60, &Opts::default());
    let t = texts(&f);
    let (i, two) = under(&t, "Tmux Agent Sidebar");
    assert!(!t[i].contains("agent-ui"), "{:?}", t[i]);
    let p = two.find("agent-ui").unwrap_or_else(|| panic!("{two:?}"));
    let e = two.find("Edit layout.rs").unwrap_or_else(|| panic!("{two:?}"));
    assert!(p < e, "{two:?}");
    assert!(f.rows[i + 1].segs.contains(&seg("agent-ui", PROJECT_INK)), "{:?}", f.rows[i + 1].segs);
    // The words keep their own colour after it.
    assert!(f.rows[i + 1].segs.iter().any(|s| s.text.contains("Edit layout.rs") && s.fg != Ink::Pal(PROJECT_INK)), "{:?}", f.rows[i + 1].segs);
}

/// A project and no words of its own: the placeholder after it; and
/// [`project_line`] with no words at all is the project alone.
#[test]
fn a_project_without_words() {
    let v = proj_day();
    let t = texts(&layout(&v, 60, 60, &Opts::default()));
    let (i, two) = under(&t, "Pty bug sweep");
    assert!(!t[i].contains("tmux-pty-mcp"), "{:?}", t[i]);
    assert!(two.contains("tmux-pty-mcp · no activity yet"), "{two:?}");
    assert_eq!(project_line("agent-ui", Vec::new(), false, 30, PLACEHOLDER, 3), vec![seg("agent-ui", PROJECT_INK)]);
}

/// No project (a bare `~/`, or no slash at all): the second line exactly
/// as before, and no project anywhere on the card.
#[test]
fn no_project_no_change() {
    let v = proj_day();
    let t = texts(&layout(&v, 60, 60, &Opts::default()));
    let (i, two) = under(&t, "Lost suit jacket");
    assert!(!t[i].contains("~/") && two.trim_start().starts_with("Found it "), "{two:?}");
    let (_, two) = under(&t, "Plain title");
    assert!(two.trim_start().starts_with("Old news "), "{two:?}");
    let a = Agent { project: "~/".into(), ..v.spaces[0].agents[0].clone() };
    assert_eq!(project_of(&a), None);
}

/// A NEEDS YOU card: the title alone on line one, the project before the
/// question on line two.
#[test]
fn a_needs_card_moves_its_project_down() {
    let v = proj_day();
    let f = layout(&v, 44, 60, &Opts::default());
    let t = texts(&f);
    let i = t.iter().position(|l| l.starts_with(" ▌") && l.contains("Kua Yu focus timing")).unwrap_or_else(|| panic!("{t:#?}"));
    assert!(!t[i].contains("tmux/") && t[i + 1].contains("tmux · Which deck?"), "{:?}\n{:?}", t[i], t[i + 1]);
    assert!(f.rows[i + 1].segs.contains(&seg("tmux", PROJECT_INK)), "{:?}", f.rows[i + 1].segs);
}

/// A paused card: its project, then `paused`.
#[test]
fn a_paused_card_keeps_its_project() {
    let v = proj_day();
    let t = texts(&layout(&v, 60, 60, &Opts::default()));
    let (i, two) = under(&t, "Island resize spring");
    assert!(!t[i].contains("cua-notch"), "{:?}", t[i]);
    assert!(two.contains("cua-notch · paused"), "{two:?}");
}

/// Narrow: the words clip first; the project keeps at least its short form
/// (`tmux-pt…`), every line its width, at every width a second line has.
#[test]
fn narrow_lines_clip_the_words_first() {
    let v = proj_day();
    for w in [26u16, 30, 34, 40, 44] {
        let f = layout(&v, w, 60, &Opts::default());
        let t = texts(&f);
        for (needle, proj) in [("Tmux Agent", "agent-ui"), ("Pty bug", "tmux-pt")] {
            let Some(i) = t.iter().position(|l| l.contains(needle)) else { continue };
            let two = &t[i + 1];
            assert!(two.contains(proj), "{w}: {two:?}\n{t:#?}");
            assert_eq!(UnicodeWidthStr::width(two.as_str()), usize::from(w), "{w}: {two:?}");
        }
    }
    // The rule itself: words to PROJECT_WORDS first, then the short form.
    let words = || vec![seg("› ", "blue"), seg("Running cargo test", "overlay2")];
    let at = |room: usize| project_line("tmux-pty-mcp", words(), true, room, PLACEHOLDER, 3).iter().map(|s| s.text.clone()).collect::<String>();
    assert_eq!(at(40), "tmux-pty-mcp › Running cargo test");
    assert_eq!(at(23), "tmux-pty-mcp › Running…");
    assert_eq!(at(18), "tmux-pt… › Runnin…");
    assert_eq!(at(10), "tmux-pty-…");
    assert_eq!(at(5), "tmux…");
}

/// The extras give way before the words go under the project: wherever a
/// diff badge stays on line two, the words past `agent-ui › ` keep their
/// whole or DOING_MIN cells; wide, the badge is there.
#[test]
fn the_badge_goes_before_the_words() {
    use crate::insight::{DiffStat, Insight};
    let ins = Insight {
        // (Its in-progress todo: `› Running cargo test`.)
        todo: Some("Running cargo test".into()),
        diff: Some(DiffStat { added: 48, removed: 12, files: 3 }),
        diff_known: true,
        touched: 3,
        ..Default::default()
    };
    let map: std::collections::BTreeMap<String, Insight> = [("@1".to_string(), ins)].into_iter().collect();
    let mut v = lettered(view(vec![a("main", 1, "running", "agent-ui/Tmux Agent Sidebar")], None));
    crate::insight::fill(&mut v, &map);
    let mut badged = 0;
    for w in 26u16..=60 {
        let t = texts(&layout(&v, w, 30, &Opts::default()));
        let (_, two) = under(&t, "Tmux Agen");
        let Some(at) = two.find("agent-ui › ") else { panic!("{w}: {two:?}") };
        if two.contains("+48") {
            badged += 1;
            let words: String = two[at + "agent-ui › ".len()..].chars().take_while(|&c| c != '+').collect();
            let kept = UnicodeWidthStr::width(words.trim_end());
            assert!(kept >= DOING_MIN.min("Running cargo test".len()), "{w}: {two:?}");
        }
    }
    assert!(badged > 0, "the badge never shows");
    let t = texts(&layout(&v, 34, 30, &Opts::default()));
    assert!(!under(&t, "Tmux Agen").1.contains("+48"), "{t:#?}");
}

/// A paused card short of room: the project alone before `paused` would
/// be cut (`agent-ui · pau…` never); `paused` is whole or not there.
#[test]
fn paused_stays_whole_after_a_project() {
    let v = lettered(view(vec![a("main", 1, "paused", "averyverylongproject/Island resize spring")], None));
    for w in 26u16..=60 {
        let t = texts(&layout(&v, w, 30, &Opts::default()));
        let (_, two) = under(&t, "Island");
        assert!(two.contains("averyve"), "{w}: {two:?}");
        assert!(!two.contains("pau…") && (two.contains("paused") || !two.contains("pau")), "{w}: {two:?}");
    }
    // The rule: under the shortest form's cells, the project alone.
    let text = |least: usize| {
        project_line("agent-ui", vec![bold("paused", PAUSED_HUE)], false, 16, PLACEHOLDER, least).iter().map(|s| s.text.clone()).collect::<String>()
    };
    assert_eq!(text(6), "agent-ui");
    assert_eq!(text(3), "agent-ui · paus…");
}

/// Only `›` and `>` take the space form; a KEPT row's `? ` takes ` · `.
#[test]
fn only_marks_take_the_space() {
    assert!(opens_with_mark(&[seg("› ", "blue"), seg("Running", "overlay2")]));
    assert!(opens_with_mark(&[seg(PROMPT_MARK, PLACEHOLDER), seg("fix it", "overlay2")]));
    assert!(!opens_with_mark(&[seg("? ", BACK_HUE), bold(KEPT_ASK, BACK_HUE)]));
    assert!(!opens_with_mark(&[seg("Which deck?", "sub")]));
    let line = |m| project_line("agent-ui", vec![seg("? ", BACK_HUE), bold(KEPT_ASK, BACK_HUE)], m, 40, PLACEHOLDER, 3).iter().map(|s| s.text.clone()).collect::<String>();
    assert_eq!(line(false), "agent-ui · ? still need this?");
}

/// A project is trimmed, a blank one is none; a bare `foo/` (no title
/// past it) is said once, as the title, never again on line two.
#[test]
fn blank_and_bare_projects() {
    let v = proj_day();
    let base = v.spaces[0].agents[0].clone();
    let with = |title: &str, project: &str, short: &str| Agent { title: title.into(), project: project.into(), short_title: short.into(), ..base.clone() };
    assert_eq!(project_of(&with(" tmux /x", " tmux /", "x")), Some("tmux".into()));
    assert_eq!(project_of(&with("  /x", "  /", "x")), None);
    let bare = with("foo/", "foo/", "");
    assert_eq!((short_title(&bare), project_of(&bare)), ("foo".to_string(), None));
    let v = lettered(view(vec![a("main", 1, "running", "foo/")], None));
    let t = texts(&layout(&v, 44, 30, &Opts::default()));
    let (i, two) = under(&t, " foo ");
    assert!(!t[i].contains("foo/") && !two.contains("foo"), "{:?}\n{two:?}", t[i]);
}

/// The renders the report quotes (`cargo test print_project -- --ignored
/// --nocapture`).
#[test]
#[ignore]
fn print_project_cards() {
    let v = proj_day();
    for w in [60u16, 44, 40, 34, 26] {
        let f = layout(&v, w, 40, &Opts::default());
        println!("--- full {w}");
        for l in texts(&f).iter().filter(|l| !l.trim().is_empty()) {
            println!("|{l}|");
        }
    }
}
