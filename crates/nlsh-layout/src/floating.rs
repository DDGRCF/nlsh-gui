//! Floating panes retain their slots in the logical tree. Only the tiled
//! projection skips them, so docking restores exact split ratios and tabs.
use crate::LayoutTree;
use nlsh_core::{NormalizedRect as Rect, PaneId, Region};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct FloatingLayer {
    // Back to front. Inactive records remember their last free position.
    windows: Vec<Window>,
    pub concealed: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Window {
    id: PaneId,
    bounds: [f32; 4],
    active: bool,
}
impl FloatingLayer {
    pub fn active(&self, id: PaneId) -> bool {
        self.windows.iter().any(|w| w.id == id && w.active)
    }
    pub fn bounds(&self, id: PaneId) -> Option<Rect> {
        self.windows
            .iter()
            .find(|w| w.id == id && w.active)
            .map(Window::rect)
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (PaneId, Rect)> + '_ {
        self.windows
            .iter()
            .filter(|w| w.active)
            .map(|w| (w.id, w.rect()))
    }
    pub fn set(&mut self, id: PaneId, r: Rect) {
        if let Some(win) = self.windows.iter_mut().find(|w| w.id == id && w.active) {
            let w = r.w.clamp(0.15, 1.);
            let h = r.h.clamp(0.12, 1.);
            win.bounds = [r.x.clamp(0., 1. - w), r.y.clamp(0., 1. - h), w, h];
        }
    }
    pub(crate) fn raise(&mut self, id: PaneId) {
        if let Some(i) = self.windows.iter().position(|w| w.active && w.id == id) {
            self.concealed = false;
            self.windows[i..].rotate_left(1);
        }
    }
    pub(crate) fn remap(&mut self, map: &std::collections::HashMap<PaneId, PaneId>) {
        let mut seen = std::collections::HashSet::new();
        self.windows.retain_mut(|w| {
            let Some(&id) = map.get(&w.id) else {
                return false;
            };
            if !seen.insert(id) {
                return false;
            }
            w.id = id;
            let [x, y, width, height] = w.bounds;
            x >= 0.
                && y >= 0.
                && width >= 0.15
                && height >= 0.12
                && x + width <= 1.00001
                && y + height <= 1.00001
        });
    }
    pub(crate) fn retain(&mut self, keep: impl Fn(PaneId) -> bool) {
        self.windows.retain(|w| keep(w.id));
    }
    pub(crate) fn same_geometry(&self, other: &Self) -> bool {
        self.concealed == other.concealed
            && self.windows.len() == other.windows.len()
            && self.windows.iter().all(|w| other.windows.contains(w))
    }
}
impl Window {
    fn rect(&self) -> Rect {
        let [x, y, w, h] = self.bounds;
        Rect { x, y, w, h }
    }
}
impl LayoutTree {
    pub fn set_floating(&mut self, id: PaneId, active: bool, region: Option<Region>) {
        if !self.contains(id) || self.hidden.contains(&id) {
            return;
        }
        self.zoomed = None;
        let count = self.floating.iter().count();
        if let Some(win) = self.floating.windows.iter_mut().find(|w| w.id == id) {
            win.active = active;
        } else if active {
            let offset = (count % 5) as f32 * 0.045;
            self.floating.windows.push(Window {
                id,
                active,
                bounds: [0.18 + offset, 0.16 + offset, 0.56, 0.60],
            });
        }
        if let (Some(reg), Some(mut r)) = (region, self.floating.bounds(id)) {
            let (x, y) = reg.target_center();
            r.x = x * (1. - r.w);
            r.y = y * (1. - r.h);
            self.floating.set(id, r);
        }
        if !active && self.floating.iter().all(|(id, _)| self.hidden.contains(&id)) {
            self.reapply_preset();
        }
        self.focus(id);
        if self.floating.iter().next().is_none() {
            self.floating.concealed = false;
        }
    }
    pub fn toggle_float_layer(&mut self) -> bool {
        let Some((front, _)) = self
            .floating
            .iter()
            .filter(|(id, _)| !self.hidden.contains(id))
            .next_back()
        else {
            return false;
        };
        let next = if self.floating.concealed {
            front
        } else {
            let s = self.unzoomed_snapshot();
            let Some(id) = s
                .visible_panes
                .iter()
                .map(|p| p.0)
                .filter(|id| !self.floating.active(*id))
                .min_by_key(|id| (*id != self.focused, Some(*id) != self.previous))
            else {
                return false;
            };
            self.floating.concealed = true;
            id
        };
        self.zoomed = None;
        self.focus(next);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nlsh_core::{Dir, SpawnLayout, Step, UiOp};

    fn pair() -> LayoutTree {
        LayoutTree::group(&[PaneId(1), PaneId(2)]).unwrap()
    }
    fn op(t: &mut LayoutTree, id: u32, op: UiOp) {
        t.apply_ui(PaneId(id), op, None, None, None, None).unwrap();
    }

    #[test]
    fn float_reflows_and_restores_custom_slot() {
        let mut t = pair();
        assert!(t.set_split_ratio(&[], 0.36));
        let root = t.root.clone();
        let rects = t.all_rects();
        op(&mut t, 2, UiOp::Float);
        assert_eq!(t.all_rects()[&PaneId(1)], Rect::full());
        let r = t.floating.bounds(PaneId(2)).unwrap();
        t.apply_ui(
            PaneId(2),
            UiOp::Resize,
            None,
            None,
            Some(Dir::H),
            Some(Step::Smaller),
        )
        .unwrap();
        assert!(t.floating.bounds(PaneId(2)).unwrap().w < r.w);
        op(&mut t, 2, UiOp::Tile);
        assert_eq!(t.root, root);
        assert_eq!(t.all_rects(), rects);
    }
    #[test]
    fn layer_focus_and_last_tile_exit() {
        let mut t = LayoutTree::group(&[PaneId(1), PaneId(2), PaneId(3)]).unwrap();
        op(&mut t, 1, UiOp::Float);
        op(&mut t, 3, UiOp::Float);
        op(&mut t, 1, UiOp::Focus);
        assert_eq!(t.snapshot().visible_panes.last().unwrap().0, PaneId(1));
        assert!(t.toggle_float_layer());
        assert_eq!(t.focused, PaneId(2));
        assert_eq!(t.snapshot().visible_panes.len(), 1);
        op(&mut t, 2, UiOp::Close);
        assert_eq!(t.snapshot().visible_panes.len(), 2);
        assert!(!t.toggle_float_layer());
        op(&mut t, 3, UiOp::Hide);
        op(&mut t, 1, UiOp::Tile);
        assert!(!t.toggle_float_layer());
        op(&mut t, 3, UiOp::Show);
        assert!(t.floating.active(PaneId(3)));
    }
    #[test]
    fn floating_history_and_project_remap() {
        let mut t = pair();
        let before = t.clone();
        t.set_floating(PaneId(2), true, Some(Region::BottomRight));
        t.commit_layout(&before, "float");
        let r = t.floating.bounds(PaneId(2)).unwrap();
        assert_eq!(t.undo_layout(), Some("float"));
        assert!(!t.floating.active(PaneId(2)));
        assert_eq!(t.redo_layout(), Some("float"));
        let (restored, map) = t.restored(&mut pair()).unwrap();
        assert_eq!(restored.floating.bounds(map[&PaneId(2)]), Some(r));
        assert_eq!(restored.focused, map[&PaneId(2)]);
    }
    #[test]
    fn new_float_preserves_tiled_geometry_and_undo_is_atomic() {
        let mut t = pair();
        t.arrange(crate::Preset::Columns);
        let before = t.clone();
        let id = t.spawn_floating();
        for (pane, rect) in before.all_rects() {
            assert_eq!(t.all_rects()[&pane], rect);
        }
        assert_eq!(t.focused, id);
        assert!(t.floating.active(id));
        t.commit_layout(&before, "new");
        assert_eq!(t.undo_layout(), Some("new"));
        assert_eq!(t.all_rects(), before.all_rects());
        assert!(t.hidden.contains(&id));
        assert_eq!(t.redo_layout(), Some("new"));
        assert!(t.floating.active(id));
        t.set_floating(id, false, None);
        assert!((t.all_rects()[&id].w - 1. / 3.).abs() < 0.001);
    }

    #[test]
    fn shrinking_window_preserves_remembered_bounds() {
        let mut t = pair();
        t.set_floating(PaneId(1), true, Some(Region::BottomRight));
        let r = t.all_rects()[&PaneId(1)];
        t.set_min_tile(0.8, 1.2);
        let small = t.all_rects()[&PaneId(1)];
        assert_eq!((small.w, small.h), (0.8, 1.));
        assert_eq!((small.x + small.w, small.y + small.h), (1., 1.));
        t.set_min_tile(0.1, 0.1);
        assert_eq!(t.all_rects()[&PaneId(1)], r);
    }

    #[test]
    fn projected_tabs_keep_original_order() {
        let mut t = LayoutTree::new();
        for _ in 0..2 {
            t.apply_spawn(SpawnLayout::Stack, None, None, None);
        }
        op(&mut t, 2, UiOp::Float);
        assert_eq!(t.cycle_stack_tab(PaneId(1), 1), Some(PaneId(3)));
        op(&mut t, 2, UiOp::Focus);
        assert!(t.snapshot().visible_panes.iter().any(|p| p.0 == PaneId(3)));
        op(&mut t, 2, UiOp::Tile);
        let s = t.snapshot();
        assert_eq!(s.stack_bars[0].panes, [PaneId(1), PaneId(2), PaneId(3)]);
        assert_eq!(s.stack_bars[0].active_idx, 1);
    }
}
