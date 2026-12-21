//! Project-local layout transactions. PTYs, pane IDs and the allocator never rewind.
use crate::{LayoutNode as Node, LayoutTree, Preset};
use nlsh_core::PaneId;
use std::{collections::VecDeque, sync::Arc};

const LIMIT: usize = 64;

#[derive(Debug, Default, Clone)]
pub(crate) struct Timeline {
    past: VecDeque<Arc<Entry>>,
    future: VecDeque<Arc<Entry>>,
}

#[derive(Debug)]
struct Entry {
    label: &'static str,
    root: Node,
    floating: crate::FloatingLayer,
    hidden: Vec<PaneId>,
    focused: PaneId,
    previous: Option<PaneId>,
    recent: Vec<PaneId>,
    zoomed: Option<PaneId>,
    preset: Option<Preset>,
}

impl Entry {
    fn capture(view: &LayoutTree, label: &'static str) -> Arc<Self> {
        Arc::new(Self {
            label,
            root: view.root.clone(),
            floating: view.floating.clone(),
            hidden: view.hidden.clone(),
            focused: view.focused,
            previous: view.previous,
            recent: view.history.clone(),
            zoomed: view.zoomed,
            preset: view.preset,
        })
    }

    // Only restore IDs that still belong to this project. Newer sessions stay
    // available in the picker and keep running even if redo is later discarded.
    fn project(&self, live: &LayoutTree) -> Option<LayoutTree> {
        let mut next = live.clone();
        next.root = prune(&self.root, live)?;
        next.floating = self.floating.clone();
        next.floating.retain(|id| live.contains(id));
        next.hidden = self
            .hidden
            .iter()
            .copied()
            .filter(|id| live.contains(*id))
            .collect();
        for id in live.all_panes() {
            if !next.contains(id) {
                next.hidden.push(id);
            }
        }
        let mut visible = next.unzoomed_snapshot();
        if visible.visible_panes.is_empty() {
            next.floating.concealed = false;
            visible = next.unzoomed_snapshot();
        }
        let active = |id: &PaneId| visible.visible_panes.iter().any(|(p, _)| p == id);
        next.focused = Some(self.focused)
            .filter(active)
            .or_else(|| self.recent.iter().rev().copied().find(active))
            .unwrap_or(visible.visible_panes.first()?.0);
        next.previous = self
            .previous
            .filter(|&id| id != next.focused && live.contains(id));
        next.history = self
            .recent
            .iter()
            .copied()
            .filter(|&id| id != next.focused && live.contains(id))
            .collect();
        next.zoomed = self.zoomed.filter(|&id| id == next.focused);
        next.preset = self.preset;
        Some(next)
    }
}

fn prune(node: &Node, live: &LayoutTree) -> Option<Node> {
    match node {
        Node::Leaf(id) => live.contains(*id).then_some(Node::Leaf(*id)),
        Node::Stack { panes, active_idx } => {
            let group: Vec<_> = panes
                .iter()
                .copied()
                .filter(|id| live.contains(*id))
                .collect();
            match group.as_slice() {
                [] => None,
                [id] => Some(Node::Leaf(*id)),
                _ => {
                    let index = group
                        .iter()
                        .position(|id| Some(id) == panes.get(*active_idx))
                        .unwrap_or_else(|| (*active_idx).min(group.len() - 1));
                    Some(Node::Stack {
                        panes: group,
                        active_idx: index,
                    })
                }
            }
        }
        Node::Split {
            axis,
            ratio,
            first,
            second,
        } => match (prune(first, live), prune(second, live)) {
            (Some(a), Some(b)) => Some(Node::Split {
                axis: *axis,
                ratio: *ratio,
                first: Box::new(a),
                second: Box::new(b),
            }),
            (a, b) => a.or(b),
        },
    }
}

// Focus and the selected tab belong to the snapshot, but navigating alone
// must never consume an undo step or invalidate a redo.
fn same_shape(a: &Node, b: &Node) -> bool {
    match (a, b) {
        (Node::Stack { panes: x, .. }, Node::Stack { panes: y, .. }) => x == y,
        (
            Node::Split {
                axis: x,
                ratio: r,
                first: a,
                second: b,
            },
            Node::Split {
                axis: y,
                ratio: s,
                first: c,
                second: d,
            },
        ) => x == y && r == s && same_shape(a, c) && same_shape(b, d),
        _ => a == b,
    }
}

impl LayoutTree {
    fn same_layout(&self, other: &Self) -> bool {
        self.zoomed.is_some() == other.zoomed.is_some()
            && self.preset == other.preset
            && self.hidden == other.hidden
            && self.floating.same_geometry(&other.floating)
            && same_shape(&self.root, &other.root)
    }

    /// Commit at the interaction boundary. An outer transaction replaces
    /// nested commits, so a multi-step command or drag is a single action.
    pub fn commit_layout(&mut self, before: &Self, label: &'static str) {
        self.timeline = before.timeline.clone();
        if self.same_layout(before) {
            return;
        }
        let history = Arc::make_mut(&mut self.timeline);
        history.future.clear();
        history.past.push_back(Entry::capture(before, label));
        if history.past.len() > LIMIT {
            history.past.pop_front();
        }
    }

    // Prune at mutation time, keeping the toolbar's per-frame checks O(1).
    pub(super) fn trim_history(&mut self) {
        for redo in [false, true] {
            loop {
                let entries = if redo {
                    &self.timeline.future
                } else {
                    &self.timeline.past
                };
                let Some(entry) = entries.back() else { break };
                if entry
                    .project(self)
                    .is_some_and(|next| !self.same_layout(&next))
                {
                    break;
                }
                let timeline = Arc::make_mut(&mut self.timeline);
                if redo {
                    timeline.future.pop_back();
                } else {
                    timeline.past.pop_back();
                }
            }
        }
    }

    pub fn has_layout_history(&self, redo: bool) -> bool {
        if redo {
            !self.timeline.future.is_empty()
        } else {
            !self.timeline.past.is_empty()
        }
    }

    pub fn undo_layout(&mut self) -> Option<&'static str> {
        self.navigate_history(false)
    }

    pub fn redo_layout(&mut self) -> Option<&'static str> {
        self.navigate_history(true)
    }

    fn navigate_history(&mut self, redo: bool) -> Option<&'static str> {
        loop {
            let timeline = Arc::make_mut(&mut self.timeline);
            let entry = if redo {
                &mut timeline.future
            } else {
                &mut timeline.past
            }
            .pop_back()?;
            let Some(mut next) = entry.project(self) else {
                continue;
            };
            if self.same_layout(&next) {
                continue;
            }
            let timeline = Arc::make_mut(&mut next.timeline);
            let opposite = if redo {
                &mut timeline.past
            } else {
                &mut timeline.future
            };
            opposite.push_back(Entry::capture(self, entry.label));
            next.trim_history();
            *self = next;
            return Some(entry.label);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nlsh_core::{SpawnLayout, UiOp};

    fn add(tree: &mut LayoutTree) -> PaneId {
        let before = tree.clone();
        let id = tree.apply_spawn(SpawnLayout::Split, None, None, None);
        tree.commit_layout(&before, "新建");
        id
    }

    #[test]
    fn new_panes_are_parked_and_branching_never_reuses_an_id() {
        let mut t = LayoutTree::new();
        let b = add(&mut t);
        let c = add(&mut t);
        let original = t.root.clone();
        assert_eq!(t.undo_layout(), Some("新建"));
        assert_eq!(t.hidden, [c]);
        assert_eq!(t.focused, b);
        t.undo_layout().unwrap();
        assert_eq!(t.focused, PaneId(1));
        assert_eq!(t.pane_count(), 3);
        t.redo_layout().unwrap();
        t.redo_layout().unwrap();
        assert_eq!(t.root, original);
        assert_eq!(t.focused, c);
        t.undo_layout().unwrap();
        let d = add(&mut t);
        assert!(d > c && t.hidden.contains(&c));
        assert_eq!(t.redo_layout(), None);
    }

    #[test]
    fn exit_prunes_dead_ids_and_skips_empty_steps() {
        let mut t = LayoutTree::new();
        let b = add(&mut t);
        let c = add(&mut t);
        t.apply_ui(c, UiOp::Close, None, None, None, None).unwrap();
        t.undo_layout().unwrap();
        assert_eq!(t.hidden, [b]);
        t.redo_layout().unwrap();
        assert_eq!(t.focused, b);
        assert!(!t.contains(c));
        t.undo_layout().unwrap();
        t.apply_ui(b, UiOp::Close, None, None, None, None).unwrap();
        assert!(!t.has_layout_history(true));
        assert_eq!(t.redo_layout(), None);
    }

    #[test]
    fn gestures_and_plans_commit_once_and_history_is_session_only() {
        let mut t = LayoutTree::new();
        let before = t.clone();
        let b = add(&mut t);
        for i in 20..70 {
            t.set_split_ratio(&[], i as f32 / 100.);
        }
        t.apply_ui(b, UiOp::Zoom, None, None, None, None).unwrap();
        t.commit_layout(&before, "组合");
        let after = t.root.clone();
        let mut cold: LayoutTree =
            serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert!(cold.undo_layout().is_none());
        assert_eq!(t.undo_layout(), Some("组合"));
        assert!(t.undo_layout().is_none());
        t.redo_layout().unwrap();
        assert_eq!(t.root, after);
        assert_eq!(t.zoomed, Some(b));
        assert_eq!(t.focused, b);
    }

    #[test]
    fn long_history_round_trips_presets_and_stack_selection() {
        let mut t = LayoutTree::new();
        let b = add(&mut t);
        let c = t.apply_spawn(SpawnLayout::Stack, None, None, Some(b));
        for i in 0..90 {
            let before = t.clone();
            t.arrange(if i % 2 == 0 {
                Preset::Rows
            } else {
                Preset::Columns
            });
            t.commit_layout(&before, "布局");
        }
        let last = t.root.clone();
        for _ in 0..LIMIT {
            t.undo_layout().unwrap();
        }
        assert!(t.undo_layout().is_none());
        let before = t.clone();
        t.cycle_stack_tab(c, 0);
        t.commit_layout(&before, "焦点");
        for _ in 0..LIMIT {
            t.redo_layout().unwrap();
        }
        assert_eq!(t.root, last);
        assert_eq!(t.focused, c);
    }

    #[test]
    fn mixed_edits_never_duplicate_lose_or_revive_a_session() {
        use std::collections::BTreeSet;
        let mut tree = LayoutTree::new();
        tree.set_min_tile(0.18, 0.20);
        let mut live = BTreeSet::from([tree.focused]);
        let mut seed = 30917_u32;
        for _ in 0..5000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let before = tree.clone();
            let id = tree.all_panes()[seed as usize % live.len()];
            let op = (seed >> 16) % 13;
            match op {
                0 => {
                    tree.undo_layout();
                }
                1 => {
                    tree.redo_layout();
                }
                2 if live.len() > 1 => {
                    tree.apply_ui(id, UiOp::Close, None, None, None, None)
                        .unwrap();
                    live.remove(&id);
                }
                _ => {
                    match op {
                        3..=5 if live.len() < 18 => {
                            let mode = if op == 3 {
                                SpawnLayout::Stack
                            } else {
                                SpawnLayout::Split
                            };
                            let new = tree.apply_spawn(mode, None, None, None);
                            assert!(live.insert(new));
                        }
                        6 => {
                            tree.cycle_layout(false);
                        }
                        7 => {
                            tree.set_split_ratio(&[], 0.2 + (seed % 60) as f32 / 100.);
                        }
                        _ => {
                            let ui = match op {
                                8 => UiOp::Hide,
                                9 => UiOp::Zoom,
                                10 => UiOp::Unzoom,
                                _ => UiOp::Focus,
                            };
                            let _ = tree.apply_ui(id, ui, None, None, None, None);
                        }
                    }
                    tree.commit_layout(&before, "测试");
                }
            }
            assert_eq!(tree.pane_count(), live.len());
            assert_eq!(tree.all_panes().into_iter().collect::<BTreeSet<_>>(), live);
            assert!(
                tree.unzoomed_snapshot()
                    .visible_panes
                    .iter()
                    .any(|(id, _)| *id == tree.focused),
                "op={op} {id} prev={:?} cur={:?} f={:?}",
                before.root,
                tree.root,
                tree.focused
            );
            assert!(tree.zoomed.is_none_or(|id| id == tree.focused));
            assert!(tree.timeline.past.len() + tree.timeline.future.len() <= LIMIT);
        }
    }
}
