use super::motion::norm_to_rect;
use nlsh_core::{Dir, NormalizedRect, PaneId};
use nlsh_layout::{LayoutNode, LayoutTree};

type Point = (f32, f32);
type Rect = [f32; 4];

// Collect whole containers in snapshot order. Tabs always travel together.
fn slots<'a>(node: &'a mut LayoutNode, out: &mut Vec<&'a mut LayoutNode>) {
    match node {
        LayoutNode::Split { first, second, .. } => {
            slots(first, out);
            slots(second, out);
        }
        _ => out.push(node),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Landing {
    Index(usize),
    Stack(PaneId),
}

// Compare shared edges in workspace coordinates, independent of animation and zoom.
// A corner alone is not a neighbour. Ties keep the topmost/leftmost slot.
fn neighbour(bounds: &[(PaneId, NormalizedRect)], from: usize, dir: Dir) -> Option<usize> {
    let project = |r: NormalizedRect| {
        if matches!(dir, Dir::Left | Dir::Right | Dir::V) {
            (r.x, r.w, r.y, r.y + r.h)
        } else {
            (r.y, r.h, r.x, r.x + r.w)
        }
    };
    let (pos, size, start, end) = project(bounds[from].1);
    let mut best = None;
    let mut overlap = 0.0;
    for (i, &(_, r)) in bounds.iter().enumerate() {
        let (other, len, a, b) = project(r);
        let gap = if dir.is_second_side() {
            other - (pos + size)
        } else {
            pos - (other + len)
        };
        let shared = end.min(b) - start.max(a);
        if i != from && gap.abs() < 1e-5 && shared > overlap + 1e-5 {
            best = Some(i);
            overlap = shared;
        }
    }
    best
}

fn tile_slot(node: &LayoutNode, layer: &nlsh_layout::FloatingLayer) -> bool {
    match node {
        LayoutNode::Leaf(id) => !layer.active(*id),
        LayoutNode::Stack { panes, .. } => panes.iter().any(|id| !layer.active(*id)),
        _ => false,
    }
}

pub(super) fn move_focused(layout: &mut LayoutTree, dir: Dir) {
    if let Some(mut rect) = layout.floating.bounds(layout.focused) {
        let before = layout.clone();
        match dir {
            Dir::Left => rect.x -= 0.05,
            Dir::Right => rect.x += 0.05,
            Dir::Up => rect.y -= 0.05,
            Dir::Down => rect.y += 0.05,
            _ => return,
        }
        layout.zoomed = None;
        layout.floating.set(layout.focused, rect);
        layout.commit_layout(&before, "移动悬浮面板");
        return;
    }
    let mut bounds = layout.unzoomed_snapshot().visible_panes;
    bounds.retain(|(id, _)| !layout.floating.active(*id));
    if bounds.len() < 2 {
        return;
    }
    let Some(from) = bounds.iter().position(|p| p.0 == layout.focused) else {
        return;
    };
    let Some(to) = neighbour(&bounds, from, dir) else {
        return;
    };
    let before = layout.clone();
    let mut cells = Vec::new();
    slots(&mut layout.root, &mut cells);
    cells.retain(|node| tile_slot(node, &layout.floating));
    let (lo, hi) = cells.split_at_mut(from.max(to));
    std::mem::swap(lo[from.min(to)], hi[0]);
    layout.zoomed = None;
    layout.commit_layout(&before, "移动面板");
}

pub(super) struct Reorder {
    bounds: Vec<(PaneId, NormalizedRect)>,
    base: LayoutNode,
    preview: LayoutTree,
    id: PaneId,
    start: Point,

    from: usize,
    landing: Landing,
    active: bool,
}

impl Reorder {
    pub fn begin(layout: &LayoutTree, id: PaneId, start: Point) -> Option<Self> {
        let mut snap = layout.snapshot();
        snap.visible_panes.retain(|(id,_)|!layout.floating.active(*id));
        if snap.visible_panes.len() < 2 {
            return None;
        }
        let from = snap.visible_panes.iter().position(|p| p.0 == id)?;
        Some(Self {
            bounds: snap.visible_panes,
            base: layout.root.clone(),
            preview: layout.clone(),
            id,
            start,

            from,
            landing: Landing::Index(from),
            active: false,
        })
    }

    pub fn valid(&self, layout: &LayoutTree) -> bool {
        layout.focused == self.id && layout.zoomed.is_none() && layout.root == self.base && layout.floating == self.preview.floating
    }

    pub fn preview(&self) -> Option<&LayoutTree> {
        self.active.then_some(&self.preview)
    }

    pub fn commit(self, layout: &mut LayoutTree) {
        if self.active && self.valid(layout) {
            let before = layout.clone();
            layout.root = self.preview.root;
            layout.commit_layout(&before, "拖动面板");
        }
    }

    #[cfg(test)]
    pub fn update(&mut self, pos: Point, ws: Rect) -> Option<Rect> {
        self.update_drag(pos, ws, false)
    }

    pub fn update_drag(&mut self, pos: Point, ws: Rect, stack: bool) -> Option<Rect> {
        let (dx, dy) = (pos.0 - self.start.0, pos.1 - self.start.1);
        if !self.active && dx * dx + dy * dy < 36. {
            return None;
        }
        self.active = true;
        if let Some(next) = self.hit(pos, ws, stack).filter(|v| *v != self.landing) {
            self.preview.root = self.base.clone();
            match next {
                Landing::Stack(target) => {
                    // Shift moves only the active page, leaving sibling sessions in place.
                    self.preview
                        .apply_ui(
                            self.id,
                            nlsh_core::UiOp::Stack,
                            Some(target),
                            None,
                            None,
                            None,
                        )
                        .ok()?;
                }
                Landing::Index(to) => {
                    let mut cells = Vec::new();
                    slots(&mut self.preview.root, &mut cells);
                    cells.retain(|node|tile_slot(node,&self.preview.floating));
                    let mut i = self.from;
                    while i != to {
                        let next = if i < to { i + 1 } else { i - 1 };
                        let (lo, hi) = cells.split_at_mut(i.max(next));
                        std::mem::swap(lo[i.min(next)], hi[0]);
                        i = next;
                    }
                }
            }
            self.landing = next;
        }
        let w = 140_f32.min(ws[2].max(1.));
        Some([
            (pos.0 - w * 0.5).clamp(ws[0], ws[0] + (ws[2] - w).max(0.)),
            (pos.1 - 16.).clamp(ws[1], ws[1] + (ws[3] - 32.).max(0.)),
            w,
            32.,
        ])
    }

    // Fixed hit regions keep the preview from chasing its own moving edges.
    fn hit(&self, pos: Point, ws: Rect, stack: bool) -> Option<Landing> {
        for (i, &(id, n)) in self.bounds.iter().enumerate() {
            let [x, y, w, h] = norm_to_rect(n, ws);
            let (u, v) = ((pos.0 - x) / w, (pos.1 - y) / h);
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                continue;
            }
            if stack && id != self.id {
                return Some(Landing::Stack(id));
            }
            return Some(Landing::Index(i));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::motion::MotionState;
    use nlsh_core::{Dir, SpawnLayout};
    use nlsh_layout::PaneRegistry;

    const WS: Rect = [0., 0., 1000., 600.];

    fn order(layout: &LayoutTree) -> Vec<u32> {
        layout
            .snapshot()
            .visible_panes
            .iter()
            .map(|(id, _)| id.0)
            .collect()
    }

    #[test]
    fn keyboard_respects_edges_ratios_and_undo() {
        let mut l = LayoutTree::new();
        move_focused(&mut l, Dir::Left);
        assert!(!l.has_layout_history(false));
        let p = l.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        l.set_split_ratio(&[], 0.35);
        let original = l.root.clone();
        move_focused(&mut l, Dir::Right);
        assert_eq!(l.root, original);
        move_focused(&mut l, Dir::Left);
        assert_eq!(l.snapshot().all_rects[&p].w, 0.35);
        let swapped = l.root.clone();
        for dir in [Dir::Down, Dir::Up, Dir::Left] {
            move_focused(&mut l, dir);
            assert_eq!(l.root, swapped);
        }
        assert_eq!(l.focused, p);
        assert_eq!(l.undo_layout(), Some("移动面板"));
        assert_eq!(l.root, original);
        assert_eq!(l.redo_layout(), Some("移动面板"));
        assert_eq!(l.snapshot().all_rects[&p].x, 0.);
    }

    #[test]
    fn keyboard_moves_whole_stack_and_uses_longest_edge() {
        let mut l = LayoutTree::new();
        let p2 = l.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        let p3 = l.apply_spawn(SpawnLayout::Split, Some(Dir::Down), None, None);
        l.set_split_ratio(&[true], 0.3);
        assert_eq!(l.focus_direction(Dir::Left), Some(PaneId(1)));
        let tab = l.apply_spawn(SpawnLayout::Stack, None, None, None);
        l.zoomed = Some(tab);
        move_focused(&mut l, Dir::Right);
        assert_eq!(l.zoomed, None);
        assert_eq!(l.focused, tab);
        assert_eq!(order(&l), [p3.0, p2.0, tab.0]);
        assert_eq!(l.snapshot().stack_bars[0].panes, [PaneId(1), tab]);
        move_focused(&mut l, Dir::Down);
        assert_eq!(l.snapshot().all_rects[&tab].w, 0.5);
        assert_eq!(l.snapshot().stack_bars[0].panes, [PaneId(1), tab]);
        l.undo_layout();
        assert_eq!(l.zoomed, Some(tab));
    }

    #[test]
    fn shift_drop_merges_only_the_dragged_page() {
        let mut l = LayoutTree::new();
        let p2 = l.apply_spawn(SpawnLayout::Split, None, None, None);
        let p3 = l.apply_spawn(SpawnLayout::Stack, None, None, None);
        let mut drag = Reorder::begin(&l, p3, (700., 12.)).unwrap();
        drag.update_drag((250., 300.), WS, true);
        assert_eq!(l.snapshot().stack_bars[0].panes, [p2, p3]);
        drag.commit(&mut l);
        assert_eq!(l.snapshot().stack_bars[0].panes, [PaneId(1), p3]);
        assert_eq!(l.focused, p3);
        assert_eq!(l.snapshot().visible_panes.len(), 2);
    }

    #[test]
    fn drag_across_two_slots_and_back() {
        let mut l = LayoutTree::new();
        l.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        let id = l.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        let mut r = Reorder::begin(&l, id, (800., 12.)).unwrap();
        assert!(r.update((804., 12.), WS).is_none());
        r.update((230., 280.), WS);
        assert_eq!(order(r.preview().unwrap()), [3, 1, 2]);
        assert_eq!(order(&l), [1, 2, 3]);
        r.update((500., 280.), WS);
        assert_eq!(order(r.preview().unwrap()), [3, 1, 2]);
        r.update((640., 280.), WS);
        assert_eq!(order(r.preview().unwrap()), [1, 3, 2]);
        r.update((820., 280.), WS);
        assert_eq!(order(r.preview().unwrap()), [1, 2, 3]);
        r.update((150., 280.), WS);
        r.commit(&mut l);
        assert_eq!(order(&l), [3, 1, 2]);
        assert_eq!(l.focused, id);
    }

    #[test]
    fn stale_drag_cannot_overwrite_new_split() {
        let mut l = LayoutTree::new();
        let id = l.apply_spawn(SpawnLayout::Split, Some(Dir::Down), None, None);
        let mut r = Reorder::begin(&l, id, (30., 312.)).unwrap();
        r.update((100., 20.), WS);
        assert_eq!(order(r.preview().unwrap()), [2, 1]);
        l.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        r.commit(&mut l);
        assert_eq!(order(&l), [1, 2, 3]);
    }

    #[test]
    fn stack_follows_pointer_and_neighbor_glides_before_release() {
        let mut l = LayoutTree::new();
        l.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        let id = l.apply_spawn(SpawnLayout::Stack, None, None, None);
        let mut motion = MotionState::default();
        motion.enabled = true;
        let registry = PaneRegistry::new();
        motion.step_workspace(0.016, false, &l, &l.snapshot(), &registry, WS);
        let mut r = Reorder::begin(&l, id, (600., 20.)).unwrap();
        motion.lifted = r.update((200., 280.), WS);
        let preview = r.preview().unwrap();
        motion.step_workspace(0.016, false, preview, &preview.snapshot(), &registry, WS);
        assert_eq!(motion.lifted.unwrap()[0], 130.);
        assert!((4.0..504.0).contains(&motion.panes[&PaneId(1)].rect[0]));
        assert_eq!(motion.drop_slot.unwrap()[0], 4.);
        r.commit(&mut l);
        assert_eq!(order(&l), [3, 1]);
        assert_eq!(l.snapshot().stack_bars[0].panes, [PaneId(2), id]);
        motion.lifted = None;
        for _ in 0..32 {
            motion.step_workspace(0.016, false, &l, &l.snapshot(), &registry, WS);
        }
        assert_eq!(motion.panes[&id].rect[0], 4.);
        assert!(motion.drop_slot.is_none());
    }

    #[test]
    fn edges_never_resplit_any_preset() {
        use nlsh_layout::Preset::*;
        for preset in [Spiral, Main, Grid, Columns, Rows] {
            let mut l = LayoutTree::new();
            for _ in 1..5 {
                l.apply_spawn(SpawnLayout::Split, None, None, None);
            }
            l.arrange(preset);
            let shape = |l: &LayoutTree| {
                l.snapshot()
                    .visible_panes
                    .into_iter()
                    .map(|(_, r)| [r.x, r.y, r.w, r.h])
                    .collect::<Vec<_>>()
            };
            let original = shape(&l);
            for dir in [Dir::Left, Dir::Up, Dir::Down, Dir::Right] {
                move_focused(&mut l, dir);
                assert_eq!(shape(&l), original);
            }
            let id = l.focused;
            let mut drag = Reorder::begin(&l, id, (900., 570.)).unwrap();
            for point in [(1., 1.), (999., 2.), (998., 599.), (1., 598.)] {
                drag.update(point, WS);
                assert_eq!(shape(drag.preview().unwrap()), original);
            }
            drag.commit(&mut l);
            assert_eq!(shape(&l), original);
            assert_eq!(l.focused, id);
            let mut expected = l.clone();
            l.apply_spawn(SpawnLayout::Split, None, None, None);
            expected.apply_spawn(SpawnLayout::Split, None, None, None);
            expected.arrange(preset);
            assert_eq!(l.root, expected.root);
        }
    }

    #[test]
    fn own_edge_cancels_preview_and_preserves_history() {
        let mut l = LayoutTree::new();
        let id = l.apply_spawn(SpawnLayout::Split, None, None, None);
        let mut drag = Reorder::begin(&l, id, (750., 15.)).unwrap();
        drag.update((220., 545.), WS);
        assert_eq!(order(drag.preview().unwrap()), [2, 1]);
        drag.update((750., 590.), WS);
        drag.commit(&mut l);
        assert_eq!(order(&l), [1, 2]);
        assert!(!l.has_layout_history(false));
    }

    #[test]
    fn nested_split_keeps_other_panes_and_all_stack_members() {
        let mut l = LayoutTree::new();
        l.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        l.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        let id = l.apply_spawn(SpawnLayout::Stack, None, None, None);
        let mut r = Reorder::begin(&l, id, (800., 20.)).unwrap();
        r.update((255., 555.), WS);
        r.commit(&mut l);
        let s = l.snapshot();
        assert_eq!(s.all_rects.len(), 4);
        assert_eq!(s.stack_bars[0].panes, [PaneId(3), id]);
        assert_eq!(s.all_rects[&PaneId(2)].h, 1.);
        assert_eq!(s.all_rects[&id].y, 0.);
        assert_eq!(s.all_rects[&id].w, 0.5);
        assert_eq!(l.focused, id);
    }
}
