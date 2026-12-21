//! Trees share one monotonic PTY id space. Parked trees never allocate ids.
use super::tree::{LayoutNode, LayoutTree};
use anyhow::{ensure, Result};
use nlsh_core::{Axis, PaneId};
use std::collections::HashMap;

impl LayoutTree {
    pub fn reserve_from(&mut self, active: &Self) {
        self.next_id = self.next_id.max(active.next_id);
    }

    pub fn group(ids: &[PaneId]) -> Result<Self> {
        ensure!(!ids.is_empty(), "请选择面板");
        let mut tree = Self::new();
        tree.root = LayoutNode::Leaf(ids[0]);
        tree.focused = ids[0];
        tree.next_id = ids.iter().map(|p| p.0).max().unwrap() + 1;
        tree.append_group(&ids[1..]);
        Ok(tree)
    }

    pub fn append_group(&mut self, ids: &[PaneId]) {
        if ids.is_empty() {
            return;
        }
        let mut node = LayoutNode::Leaf(ids[0]);
        for p in &ids[1..] {
            node = LayoutNode::Split {
                axis: Axis::Horizontal,
                ratio: 0.5,
                first: Box::new(node),
                second: Box::new(LayoutNode::Leaf(*p)),
            };
        }
        let old = std::mem::replace(&mut self.root, LayoutNode::Leaf(ids[0]));
        self.root = LayoutNode::Split {
            axis: Axis::Vertical,
            ratio: 0.5,
            first: Box::new(old),
            second: Box::new(node),
        };
        self.reapply_preset();
        self.zoomed = None;
        self.next_id = self
            .next_id
            .max(ids.iter().map(|id| id.0).max().unwrap() + 1);
    }

    pub fn restored(&self, active: &mut Self) -> Result<(Self, HashMap<PaneId, PaneId>)> {
        fn rewrite(n: &mut LayoutNode, map: &HashMap<PaneId, PaneId>) -> Result<()> {
            match n {
                LayoutNode::Leaf(id) => *id = map[id],
                LayoutNode::Stack { panes, active_idx } => {
                    ensure!(*active_idx < panes.len(), "无效标签页");
                    for id in panes {
                        *id = map[id];
                    }
                }
                LayoutNode::Split {
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    ensure!(*ratio > 0. && *ratio < 1., "无效分屏比例");
                    rewrite(first, map)?;
                    rewrite(second, map)?;
                }
            }
            Ok(())
        }
        let ids = self.all_panes();
        ensure!((1..=32).contains(&ids.len()), "工程面板数量无效");
        let mut next = active.clone();
        let map: HashMap<_, _> = ids.iter().map(|p| (*p, next.alloc_id())).collect();
        ensure!(
            map.len() == ids.len() && map.contains_key(&self.focused),
            "工程面板编号无效"
        );
        let mut tree = self.clone();
        tree.timeline = Default::default();
        rewrite(&mut tree.root, &map)?;
        tree.floating.remap(&map);
        tree.hidden = self.hidden.iter().map(|p| map[p]).collect();
        tree.focused = map[&self.focused];
        tree.previous = self.previous.and_then(|id| map.get(&id).copied());
        tree.history = self.history.iter().filter_map(|id| map.get(id).copied()).collect();
        tree.zoomed = None;
        ensure!(
            tree.snapshot()
                .visible_panes
                .iter()
                .any(|(id, _)| *id == tree.focused),
            "无效工程焦点"
        );
        if self.zoomed == Some(self.focused) {
            tree.zoomed = Some(tree.focused)
        }
        tree.next_id = next.next_id;
        active.reserve_from(&tree);
        Ok((tree, map))
    }
}
