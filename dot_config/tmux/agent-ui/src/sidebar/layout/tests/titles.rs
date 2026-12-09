//! Titles up to 32 characters: a two-line card whose title does not fit its
//! first row wraps it at a break between words onto a row of its own (one
//! background, the harness mark under the letter), the project's line under
//! that; while the rows are spare. Short of room every title clips on its row
//! as before ([`layout`] keeps the wraps only at the step the frame takes
//! without them). One long word is never broken mid-word: it clips.

use super::*;

fn long_day() -> ViewModel {
    lettered(view(
        vec![
            a("main", 1, "running", "agent-ui/Sidebar titles wrap at 32 chars").with("detail_kind", "run").with("detail", "Edit layout.rs"),
            a("main", 2, "needs-input", "chezmoi/Fix the WezTerm tab bar overflow").with("detail_kind", "ask").with("detail", "Which width?"),
            a("main", 3, "idle", "notes/Reorganizewholesemesterarchive"),
            a("main", 4, "idle", "Short one"),
        ],
        Some("@9"),
    ))
}

#[test]
fn title_wrap_breaks_at_the_last_word_that_fits() {
    assert_eq!(title_wrap("Sidebar titles wrap at 32 chars", 40), None);
    assert_eq!(title_wrap("Sidebar titles wrap at 32 chars", 22), Some(("Sidebar titles wrap at".into(), "32 chars".into())));
    assert_eq!(title_wrap("Sidebar titles wrap at 32 chars", 12), Some(("Sidebar".into(), "titles wrap at 32 chars".into())));
    // (A hyphen is a break too, and stays on line one.)
    assert_eq!(title_wrap("Cua-notch task removal", 12), Some(("Cua-notch".into(), "task removal".into())));
    // One word: never broken mid-word.
    assert_eq!(title_wrap("Reorganizewholesemesterarchive", 12), None);
    // No word fits line one at all: clipped, not wrapped.
    assert_eq!(title_wrap("Reorganize the archive", 5), None);
}

/// At 34 and 44 columns (Mack's widths) with room to spare: each long title
/// whole over two rows, its project's line under them, every row of the
/// card on one background; a short title stays one row; one long word clips.
#[test]
fn long_titles_wrap_with_room() {
    let v = long_day();
    for w in [34u16, 44] {
        let f = layout(&v, w, 40, &Opts::default());
        let t = texts(&f);
        for (title, proj) in [("Sidebar titles wrap at 32 chars", "agent-ui"), ("Fix the WezTerm tab bar overflow", "chezmoi")] {
            // Line one holds the title's first word, the row under it the
            // title's last, then the project's line.
            let first = title.split(' ').next().unwrap();
            let last = title.rsplit(' ').next().unwrap();
            let rows: Vec<usize> = (0..t.len()).filter(|&i| t[i].contains(&format!(" {first}"))).collect();
            assert!(!rows.is_empty(), "{w}: {t:#?}");
            for &i in &rows {
                assert!(!t[i].contains('…') && !t[i].contains(last), "{w}: {:?}", t[i]);
                assert!(t[i + 1].contains(last) && !t[i + 1].contains('…'), "{w}: {:?}", t[i + 1]);
                assert!(t[i + 2].contains(proj), "{w}: {:?}", t[i + 2]);
                assert_eq!(f.rows[i].bg, f.rows[i + 1].bg, "{w}: one background");
                assert_eq!(f.rows[i + 1].bg, f.rows[i + 2].bg, "{w}: one background");
            }
        }
        assert!(t.iter().any(|l| l.contains("Reorganizewholesemester")), "{w}: {t:#?}");
        check_accounting(&format!("wrap {w}"), &v, &f);
    }
}

/// A NEEDS YOU card wraps too: its title over two rows, its reason's line
/// under them.
#[test]
fn needs_you_titles_wrap() {
    let v = long_day();
    let f = layout(&v, 34, 40, &Opts::default());
    let t = texts(&f);
    let i = t.iter().position(|l| l.contains("Fix the WezTerm")).unwrap();
    assert!(!t[i].contains('…'), "{:?}", t[i]);
    assert!(t[i + 1].contains("overflow"), "{:?}", t[i + 1]);
    assert!(t[i + 2].contains("chezmoi") && t[i + 2].contains("Which"), "{:?}", t[i + 2]);
}

/// Short of room the wraps go first: the frame is the unwrapped one, every
/// card two rows, the long titles clipped on their row.
#[test]
fn tight_frames_clip_as_before() {
    let v = long_day();
    for h in 8u16..=20 {
        let f = layout(&v, 34, h, &Opts::default());
        let plain = full_layout(&v, 34, h, &Opts::default(), false, None);
        if f.step != plain.step || f.agents_step > 0 || plain.agents_step > 0 {
            assert_eq!(texts(&f), texts(&plain), "{h}");
        }
        check_accounting(&format!("tight {h}"), &v, &f);
    }
    // And the wraps only ever add rows: never a frame past its height.
    for h in 8u16..=40 {
        assert_eq!(layout(&v, 34, h, &Opts::default()).rows.len(), usize::from(h));
    }
}
