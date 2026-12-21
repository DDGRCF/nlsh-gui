use super::*;
use crate::ui::motion::norm_to_rect;

pub(super) struct Gesture {
    before: LayoutTree,
    start: (f32, f32),
    edges: (i8, i8),
    workspace: [f32; 4],
}

impl CockpitApp {
    pub(super) fn toggle_float(&mut self, id: PaneId) {
        let before = self.layout.clone();
        self.layout
            .set_floating(id, !before.floating.active(id), None);
        self.layout.commit_layout(&before, "悬浮切换");
        self.activate_terminal();
        self.hits.clear();
    }
    pub(super) fn begin_float(&mut self, id: PaneId, pos: (f32, f32), edges: (i8, i8)) {
        if self.layout.zoomed.is_some() || !self.layout.floating.active(id) {
            return;
        }
        if let Some(workspace) = self.ui.motion.last_workspace {
            self.float_drag = Some(Gesture {
                before: self.layout.clone(),
                start: pos,
                edges,
                workspace,
            });
        }
    }
    pub(super) fn drag_float(&mut self, pos: (f32, f32)) {
        let Some(g) = &self.float_drag else { return };
        let id = g.before.focused;
        if self.layout.focused != id
            || self.layout.root != g.before.root
            || !self.layout.floating.active(id)
        {
            self.finish_float(true);
            return;
        }
        let Some(mut r) = g.before.floating.bounds(id) else {
            return;
        };
        let [x, y, w, h] = g.workspace;
        let (dx, dy) = ((pos.0 - g.start.0) / w, (pos.1 - g.start.1) / h);
        let (ex, ey) = g.edges;
        if (ex, ey) == (0, 0) {
            if (pos.0 - g.start.0).hypot(pos.1 - g.start.1) < 4. {
                self.ui.float_preview = None;
                self.layout.floating.set(id, r);
                return;
            }
            r.x += dx;
            r.y += dy;
            // Restore the original slot, without changing the current layout preset.
            let edge = pos.0 <= x + 12.
                || pos.1 <= y + 12.
                || pos.0 >= x + w - 12.
                || pos.1 >= y + h - 12.;
            self.ui.float_preview = if edge {
                let mut preview = g.before.clone();
                preview.set_floating(id, false, None);
                preview
                    .snapshot()
                    .all_rects
                    .get(&id)
                    .map(|r| norm_to_rect(*r, g.workspace))
            } else {
                None
            };
        } else {
            (r.x, r.w) = stretch(r.x, r.w, dx, ex, (240. / w).max(0.15));
            (r.y, r.h) = stretch(r.y, r.h, dy, ey, (144. / h).max(0.12));
        }
        self.layout.floating.set(id, r);
    }
    pub(super) fn finish_float(&mut self, cancel: bool) {
        let dock = self.ui.float_preview.take().is_some();
        let Some(g) = self.float_drag.take() else {
            return;
        };
        let id = g.before.focused;
        if !self.layout.floating.active(id) {
            return;
        }
        if cancel || self.layout.root != g.before.root || self.layout.focused != id {
            if let Some(r) = g.before.floating.bounds(id) {
                self.layout.floating.set(id, r);
            }
            return;
        }
        if dock {
            self.layout.floating = g.before.floating.clone();
            self.layout.set_floating(id, false, None);
        }
        self.layout.commit_layout(
            &g.before,
            if dock {
                "放回布局"
            } else {
                "调整悬浮面板"
            },
        );
    }
}

fn stretch(start: f32, size: f32, delta: f32, edge: i8, min: f32) -> (f32, f32) {
    let min = min.min(size);
    if edge < 0 {
        let end = start + size;
        let left = (start + delta).clamp(0., (end - min).max(0.));
        (left, end - left)
    } else if edge > 0 {
        (start, (size + delta).clamp(min, (1. - start).max(min)))
    } else {
        (start, size)
    }
}
