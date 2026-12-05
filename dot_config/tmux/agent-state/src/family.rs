//! Parent links, descendants, kid counts (contract section 2.3 "Kids and
//! family"): pure.
//!
//! A window's parent = `@agent_child`, else `@agent_parent` unless
//! `@agent_kid_orphan` is set; ignored when it names the window itself or a
//! window not in the snapshot. Descendants `D(w)` = walk children, depth <=
//! 32, cycle-safe, **only windows in w's session** (closed-tabs/settle's
//! rule, so a verdict judges exactly what a family close closes).
//!
//! OWNER: B.

use crate::input::WindowRow;
use crate::record::{Family, KidAsk, Kids, Record};
use crate::verdict::{Busy, ShowValue};
use std::collections::{HashMap, HashSet};

/// `D(w)` walk depth cap.
pub const MAX_DEPTH: usize = 32;

/// The raw parent link of one row, before validation: `@agent_child`, else
/// `@agent_parent` unless `@agent_kid_orphan` is set; None when empty.
pub fn raw_parent(row: &WindowRow) -> Option<&str> {
    let child = row.child.trim();
    if !child.is_empty() {
        return Some(child);
    }
    if !row.kid_orphan.trim().is_empty() {
        return None;
    }
    Some(row.parent.trim()).filter(|p| !p.is_empty())
}

/// The validated links of one snapshot.
#[derive(Debug, Clone, Default)]
pub struct Graph {
    /// window_id -> validated parent.
    parent: HashMap<String, String>,
    /// window_id -> direct children, by window_index.
    children: HashMap<String, Vec<String>>,
    /// window_id -> (session, window_index).
    place: HashMap<String, (String, i64)>,
}

/// Numeric part of a window id (`@12` -> 12) for "lowest id" ordering;
/// ids that do not parse sort after every numeric one.
fn id_num(w: &str) -> u64 {
    w.trim_start_matches('@').parse::<u64>().unwrap_or(u64::MAX)
}

impl Graph {
    /// Links from every row (self-links and links to windows not in `rows`
    /// dropped).
    pub fn build(rows: &[WindowRow]) -> Graph {
        let mut g = Graph::default();
        for r in rows {
            g.place.entry(r.window_id.clone()).or_insert_with(|| (r.session.clone(), r.window_index));
        }
        for r in rows {
            let Some(p) = raw_parent(r) else { continue };
            if p == r.window_id || !g.place.contains_key(p) || g.parent.contains_key(&r.window_id) {
                continue;
            }
            g.parent.insert(r.window_id.clone(), p.to_string());
            g.children.entry(p.to_string()).or_default().push(r.window_id.clone());
        }
        let place = &g.place;
        for kids in g.children.values_mut() {
            kids.sort_by(|a, b| {
                let (sa, ia) = &place[a];
                let (sb, ib) = &place[b];
                ia.cmp(ib).then_with(|| sa.cmp(sb)).then_with(|| id_num(a).cmp(&id_num(b))).then_with(|| a.cmp(b))
            });
        }
        g
    }

    /// `family.parent`.
    pub fn parent(&self, w: &str) -> Option<&str> {
        self.parent.get(w).map(String::as_str)
    }

    /// `family.root`: the top ancestor (itself if none), cycle-safe. In a
    /// cycle the walk stops at the last window before it would revisit one.
    pub fn root(&self, w: &str) -> String {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut cur = w;
        seen.insert(cur);
        while let Some(p) = self.parent(cur) {
            if !seen.insert(p) {
                break;
            }
            cur = p;
        }
        cur.to_string()
    }

    /// `family.children`: direct children, by window_index.
    pub fn children(&self, w: &str) -> Vec<String> {
        self.children.get(w).cloned().unwrap_or_default()
    }

    /// `D(w)`: every descendant in w's session, depth <= [`MAX_DEPTH`],
    /// cycle-safe, never w itself. The walk does not pass through a child in
    /// another session (that window and its subtree are not in `D(w)`).
    /// Order: breadth first, children by window_index.
    pub fn descendants(&self, w: &str) -> Vec<String> {
        let Some((session, _)) = self.place.get(w) else { return Vec::new() };
        let mut out = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        seen.insert(w);
        let mut frontier: Vec<&str> = vec![w];
        for _depth in 1..=MAX_DEPTH {
            let mut next = Vec::new();
            for n in frontier {
                if let Some(kids) = self.children.get(n) {
                    for k in kids {
                        let same = self.place.get(k).is_some_and(|(s, _)| s == session);
                        if same && seen.insert(k.as_str()) {
                            out.push(k.clone());
                            next.push(k.as_str());
                        }
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        out
    }

    /// The `family` field for `w` (`spawn_id` = `@agent_spawn_id` non-empty).
    pub fn family(&self, w: &str, spawn_id: &str) -> Family {
        Family {
            parent: self.parent(w).map(str::to_string),
            root: self.root(w),
            children: self.children(w),
            spawn_id: Some(spawn_id.trim()).filter(|s| !s.is_empty()).map(str::to_string),
        }
    }

    /// Every window id, descendants before ancestors (a post-order over the
    /// links; members of a cycle in any stable order), so `derive` can fill
    /// each record's kids from finished descendants.
    pub fn order(&self) -> Vec<String> {
        let mut ids: Vec<&String> = self.place.keys().collect();
        ids.sort_by(|a, b| {
            let (sa, ia) = &self.place[*a];
            let (sb, ib) = &self.place[*b];
            sa.cmp(sb).then(ia.cmp(ib)).then_with(|| id_num(a).cmp(&id_num(b))).then_with(|| a.cmp(b))
        });
        let mut out = Vec::with_capacity(ids.len());
        let mut seen: HashSet<&str> = HashSet::new();
        for start in ids {
            if !seen.insert(start.as_str()) {
                continue;
            }
            // Iterative post-order: (node, next child index).
            let mut stack: Vec<(&str, usize)> = vec![(start.as_str(), 0)];
            while let Some(top) = stack.last_mut() {
                let (node, i) = *top;
                let kids = self.children.get(node).map(Vec::as_slice).unwrap_or(&[]);
                if i < kids.len() {
                    top.1 += 1;
                    let k = kids[i].as_str();
                    if seen.insert(k) {
                        stack.push((k, 0));
                    }
                } else {
                    out.push(node.to_string());
                    stack.pop();
                }
            }
        }
        out
    }
}

/// `kids` from `D(w)`'s finished records (their `v` set): `total`, `running`
/// (`v.busy` run + starting), `asking` (ask), `paused` (paused), and `ask`:
/// "the descendant with `show` failed or needs-you that ranks first: unseen
/// (`v.show.loud`) before seen, failed before needs-you, oldest `since`,
/// lowest id (LIB's `@agent_kids_ask` rank)"; its `state` is `failed` or
/// `needs-input`.
pub fn kids_of(descendants: &[&Record]) -> Kids {
    let mut k = Kids { total: descendants.len() as u32, ..Kids::default() };
    let mut best: Option<((u8, u8, i64, u64, &str), &Record)> = None;
    for d in descendants {
        match d.v.busy.value {
            Busy::Run | Busy::Starting => k.running += 1,
            Busy::Ask => k.asking += 1,
            Busy::Paused => k.paused += 1,
            Busy::None => {}
        }
        let failed = match d.v.show.value {
            ShowValue::Failed => true,
            ShowValue::NeedsYou => false,
            _ => continue,
        };
        let key = (
            if d.v.show.loud { 0 } else { 1 },
            if failed { 0 } else { 1 },
            d.since.unwrap_or(i64::MAX),
            id_num(&d.window_id),
            d.window_id.as_str(),
        );
        if best.as_ref().map_or(true, |(b, _)| key < *b) {
            best = Some((key, d));
        }
    }
    k.ask = best.map(|((_, f, ..), d)| KidAsk {
        window_id: d.window_id.clone(),
        state: if f == 0 { "failed" } else { "needs-input" }.to_string(),
    });
    k
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: &str, session: &str, idx: i64, parent: &str) -> WindowRow {
        WindowRow {
            window_id: id.into(),
            session: session.into(),
            window_index: idx,
            linked: 1,
            parent: parent.into(),
            ..WindowRow::default()
        }
    }

    #[test]
    fn raw_parent_rules() {
        let mut r = w("@1", "s", 1, "@2");
        assert_eq!(raw_parent(&r), Some("@2"));
        r.kid_orphan = "1".into();
        assert_eq!(raw_parent(&r), None);
        r.child = "@3".into();
        assert_eq!(raw_parent(&r), Some("@3"));
        assert_eq!(raw_parent(&w("@1", "s", 1, "")), None);
    }

    #[test]
    fn links_validated_and_ordered() {
        let rows = vec![
            w("@1", "s", 1, ""),
            w("@4", "s", 4, "@1"),
            w("@2", "s", 2, "@1"),
            w("@3", "s", 3, "@3"),  // self link: dropped
            w("@5", "s", 5, "@99"), // not in snapshot: dropped
        ];
        let g = Graph::build(&rows);
        assert_eq!(g.children("@1"), vec!["@2", "@4"]);
        assert_eq!(g.parent("@3"), None);
        assert_eq!(g.parent("@5"), None);
        assert_eq!(g.root("@4"), "@1");
        assert_eq!(g.root("@1"), "@1");
        let f = g.family("@2", " ");
        assert_eq!((f.parent.as_deref(), f.root.as_str(), f.spawn_id), (Some("@1"), "@1", None));
        let o = g.order();
        let pos = |x: &str| o.iter().position(|y| y == x).unwrap();
        assert!(pos("@2") < pos("@1") && pos("@4") < pos("@1"));
        assert_eq!(o.len(), 5);
    }
}
