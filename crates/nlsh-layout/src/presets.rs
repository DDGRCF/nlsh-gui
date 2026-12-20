use crate::{LayoutNode as Node, LayoutTree};
use nlsh_core::Axis::{self, Horizontal, Vertical};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Preset {
    Spiral,
    Main,
    Grid,
    Columns,
    Rows,
}

fn collect(node: &Node, out: &mut Vec<Node>) {
    match node {
        Node::Split { first, second, .. } => {
            collect(first, out);
            collect(second, out);
        }
        _ => out.push(node.clone()),
    }
}

fn pair(axis: Axis, ratio: f32, first: Node, second: Node) -> Node {
    Node::Split {
        axis,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

fn evenly(nodes: &[Node], axis: Axis) -> Node {
    if nodes.len() == 1 {
        return nodes[0].clone();
    }
    let mid = nodes.len() / 2;
    pair(
        axis,
        mid as f32 / nodes.len() as f32,
        evenly(&nodes[..mid], axis),
        evenly(&nodes[mid..], axis),
    )
}

fn spiral(nodes: &[Node], axis: Axis) -> Node {
    if nodes.len() == 1 {
        return nodes[0].clone();
    }
    let next = if axis == Vertical {
        Horizontal
    } else {
        Vertical
    };
    pair(axis, 0.5, nodes[0].clone(), spiral(&nodes[1..], next))
}

impl Preset {
    fn arrange(self, nodes: &[Node]) -> Node {
        if nodes.len() == 1 {
            return nodes[0].clone();
        }
        match self {
            Self::Spiral => spiral(nodes, Vertical),
            Self::Main => pair(
                Vertical,
                0.5,
                nodes[0].clone(),
                evenly(&nodes[1..], Horizontal),
            ),
            Self::Columns => evenly(nodes, Vertical),
            Self::Rows => evenly(nodes, Horizontal),
            Self::Grid => {
                let cols = (nodes.len() as f32).sqrt().ceil() as usize;
                let rows = nodes.len().div_ceil(cols);
                let mut start = 0;
                let lines: Vec<_> = (0..rows)
                    .map(|i| {
                        let n = nodes.len() / rows + usize::from(i < nodes.len() % rows);
                        let row = evenly(&nodes[start..start + n], Vertical);
                        start += n;
                        row
                    })
                    .collect();
                evenly(&lines, Horizontal)
            }
        }
    }
}

impl LayoutTree {
    pub(super) fn reapply_preset(&mut self) {
        let Some(preset) = self.preset else { return };
        let mut groups = vec![];
        collect(&self.root, &mut groups);
        self.root = preset.arrange(&groups);
    }

    pub fn arrange(&mut self, preset: Preset) {
        self.preset = Some(preset);
        self.reapply_preset();
        self.zoomed = None;
    }

    // Skip equivalent shapes (e.g. two panes only have two arrangements).
    pub fn cycle_layout(&mut self, backwards: bool) -> &'static str {
        let mut groups = vec![];
        collect(&self.root, &mut groups);
        let mut variants = Vec::new();
        for (preset, label) in [
            (Preset::Spiral, "递进分屏"),
            (Preset::Main, "左主右从"),
            (Preset::Grid, "均衡网格"),
            (Preset::Columns, "等宽列"),
            (Preset::Rows, "等高行"),
        ] {
            let node = preset.arrange(&groups);
            if !variants.iter().any(|(_, _, v)| *v == node) {
                variants.push((preset, label, node));
            }
        }
        let n = variants.len();
        let next = match variants.iter().position(|(_, _, v)| *v == self.root) {
            Some(i) if backwards => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
            None if backwards => n - 1,
            None => 0,
        };
        let (preset, label, node) = variants.swap_remove(next);
        self.preset = Some(preset);
        self.root = node;
        self.zoomed = None;
        label
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nlsh_core::{PaneId, SpawnLayout};
    #[test]
    fn rows_survive_add_close_and_overflow_until_manual_resize() {
        let mut t = LayoutTree::new();
        t.set_min_tile(0.2, 0.3);
        t.arrange(Preset::Rows);
        for _ in 2..=4 {
            t.apply_spawn(SpawnLayout::Split, None, None, None);
        }
        assert_eq!(t.snapshot().visible_panes.len(), 3);
        assert_eq!(t.snapshot().stack_bars[0].panes, [PaneId(3), PaneId(4)]);
        t.apply_ui(PaneId(1), nlsh_core::UiOp::Close, None, None, None, None).unwrap();
        assert!(t.snapshot().visible_panes.iter().all(|(_, r)| r.h == 0.5 && r.w == 1.));
        t.set_split_ratio(&[], 0.4);
        t.apply_spawn(SpawnLayout::Split, None, None, None);
        assert_eq!(t.snapshot().visible_panes[0].1.h, 0.4);
    }

    #[test]
    fn nested_growth_ignores_focus_and_zoom() {
        let mut t = LayoutTree::new();
        for _ in 2..=5 {
            t.focused = PaneId(1);
            t.zoomed = Some(PaneId(1));
            t.apply_spawn(SpawnLayout::Split, None, None, None);
        }
        let s = t.snapshot();
        let rects: Vec<_> = s
            .visible_panes
            .iter()
            .map(|(_, r)| [r.x, r.y, r.w, r.h])
            .collect();
        assert_eq!(
            rects,
            [
                [0., 0., 0.5, 1.],
                [0.5, 0., 0.5, 0.5],
                [0.5, 0.5, 0.25, 0.5],
                [0.75, 0.5, 0.25, 0.25],
                [0.75, 0.75, 0.25, 0.25]
            ]
        );
        let top = t.apply_spawn(SpawnLayout::Stack, None, None, None);
        let original = t.root.clone();
        for _ in 0..5 {
            t.cycle_layout(false);
            let snap = t.snapshot();
            assert_eq!(snap.visible_panes.len(), 5);
            assert_eq!(snap.stack_bars[0].panes, [PaneId(5), top]);
            assert_eq!(t.focused, top);
        }
        assert_eq!(original, t.root);
    }
}
