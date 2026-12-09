//! Number-key labels: each agent's STICKY slot (`@agent_slot`).
//!
//! The watcher gives every agent window the lowest free number when it
//! appears and frees it only when the agent goes (exits, closes, is parked);
//! the others keep theirs. So `3` means the same agent for as long as it
//! lives, in the menu and in the sidebar, whatever moves around it.
//!
//! Labels are FIXED-width: zero-padded to the digit count of the highest slot
//! in use ([`slot_width`]). With slots up to 9 they are `1`..`9`; once any
//! slot is 10 or more, every label is two digits (`03`, `12`). Equal widths
//! make the set prefix-free, and a bare `0` is NEVER a label (slots start
//! at 1). (The menu is reached by letters now, `menu/letters.rs`: no UI
//! types these digits any more.)

/// The label width for the highest slot in use: its digit count, 0 when no
/// agent has a slot.
pub fn slot_width(max_slot: Option<u32>) -> usize {
    max_slot.map_or(0, |n| n.to_string().len())
}

/// A slot as drawn: zero-padded to `width` digits.
pub fn slot_label(slot: u32, width: usize) -> String {
    format!("{slot:0width$}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_and_labels() {
        assert_eq!(slot_width(None), 0);
        assert_eq!(slot_width(Some(1)), 1);
        assert_eq!(slot_width(Some(9)), 1);
        assert_eq!(slot_width(Some(10)), 2);
        assert_eq!(slot_width(Some(99)), 2);
        assert_eq!(slot_width(Some(100)), 3);
        assert_eq!(slot_label(3, 1), "3");
        assert_eq!(slot_label(3, 2), "03");
        assert_eq!(slot_label(12, 2), "12");
        assert_eq!(slot_label(7, 3), "007");
        // Any set of slots at their width is prefix-free and has no bare 0.
        for max in 1..=120u32 {
            let w = slot_width(Some(max));
            let ls: Vec<String> = (1..=max).map(|s| slot_label(s, w)).collect();
            for a in &ls {
                assert_ne!(a, "0");
                assert_eq!(a.len(), w);
                for b in &ls {
                    assert!(a == b || !b.starts_with(a.as_str()), "{a} prefixes {b} at max={max}");
                }
            }
        }
    }
}
