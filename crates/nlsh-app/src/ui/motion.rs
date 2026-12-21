use crate::render::theme::PANE_GAP;
use nlsh_core::{AgentKind, NormalizedRect, PaneId};
use nlsh_layout::{LayoutSnapshot, LayoutTree, PaneRegistry};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// 帧率无关指数阻尼插值（dt 为帧间隔秒数，speed 越大收敛越快）
pub fn damp(cur: f32, target: f32, speed: f32, dt: f32) -> f32 {
    let alpha = 1.0 - (-dt * speed).exp();
    cur + (target - cur) * alpha
}

fn inset_rect(r: [f32; 4], scale: f32) -> [f32; 4] {
    let nw = (r[2] * scale).max(24.0);
    let nh = (r[3] * scale).max(20.0);
    [r[0] + (r[2] - nw) * 0.5, r[1] + (r[3] - nh) * 0.5, nw, nh]
}

pub(super) fn norm_to_rect(n: NormalizedRect, ws: [f32; 4]) -> [f32; 4] {
    // 共享边界先取整，再从两端扣除间隔，避免奇数尺寸下相邻面板各自舍入。
    let left = (n.x * ws[2]).round();
    let top = (n.y * ws[3]).round();
    let right = if n.x + n.w >= 0.999999 { ws[2] } else { ((n.x + n.w) * ws[2]).round() };
    let bottom = if n.y + n.h >= 0.999999 { ws[3] } else { ((n.y + n.h) * ws[3]).round() };
    [
        ws[0] + left + PANE_GAP * 0.5,
        ws[1] + top + PANE_GAP * 0.5,
        (right - left - PANE_GAP).max(1.0),
        (bottom - top - PANE_GAP).max(1.0),
    ]
}

#[derive(Debug, Clone, Copy)]
pub struct PaneVisualState {
    pub rect: [f32; 4],
    pub focus_t: f32,
    pub appear_t: f32,
    pub stack_slide_y: f32,
    pub z_boost: f32,
}

#[derive(Debug, Clone)]
pub struct GhostPaneState {
    #[allow(dead_code)]
    pub id: PaneId,
    pub agent: AgentKind,
    pub title: String,
    pub rect: [f32; 4],
    pub target_rect: [f32; 4],
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct DirRowMotion {
    pub appear_t: f32,
    pub highlight_t: f32,
    pub offset_y: f32,
}

/// 统一 UI 动效状态（Default 关闭，静态测试与离线截图直接呈现稳态；GUI 控制器运行期开启）
#[derive(Debug, Clone, Default)]
pub struct MotionState {
    pub enabled: bool,
    pub panes: HashMap<PaneId, PaneVisualState>,
    last_known_rects: HashMap<PaneId, [f32; 4]>,
    pub ghosts: Vec<GhostPaneState>,
    pub quota_bar_values: HashMap<(AgentKind, usize), f32>,
    pub quota_card_height_anim: f32,
    pub was_sidebar_expanded: bool,
    pub last_quota_agent: Option<AgentKind>,
    pub disk_bar_value: f32,
    pub sidebar_scroll_visual: f32,
    pub dir_rows: HashMap<PathBuf, DirRowMotion>,
    stack_active_panes: HashMap<Vec<PaneId>, usize>,
    pub(super) last_workspace: Option<[f32; 4]>,
    pub(super) lifted: Option<[f32; 4]>,
    pub(super) drop_slot: Option<[f32; 4]>,
    last_pane_count: usize,
    last_targets: HashMap<PaneId, [f32; 4]>,
    pub(super) moving_edges: bool,
    active_dirty: bool,
}

impl MotionState {
    pub fn quota_bar_display(&self, agent: AgentKind, idx: usize, target_pct: u8) -> f32 {
        if !self.enabled {
            return target_pct as f32;
        }
        self.quota_bar_values
            .get(&(agent, idx))
            .copied()
            .unwrap_or(0.0)
    }

    pub fn disk_bar_display(&self, target_pct: u8) -> f32 {
        if !self.enabled {
            return target_pct as f32;
        }
        self.disk_bar_value
    }

    pub fn pane_visual(
        &self,
        id: PaneId,
        target_rect: [f32; 4],
        is_focused: bool,
    ) -> PaneVisualState {
        let fallback = PaneVisualState {
            rect: target_rect,
            focus_t: if is_focused { 1.0 } else { 0.0 },
            appear_t: 1.0,
            stack_slide_y: 0.0,
            z_boost: 0.0,
        };
        if !self.enabled {
            return fallback;
        }
        self.panes.get(&id).copied().unwrap_or(fallback)
    }

    pub fn set_active(&mut self, active: bool) {
        self.active_dirty = active;
    }

    pub fn is_active(&self) -> bool {
        self.active_dirty
    }

    /// 文件名原地淡入，只有图标短暂变亮。
    pub fn mark_dir_added(&mut self, path: PathBuf) {
        self.dir_rows.insert(
            path,
            DirRowMotion {
                appear_t: 0.0,
                highlight_t: 1.0,
                offset_y:0.,
            },
        );
    }

    pub fn tree_shift(&mut self, path: PathBuf, opening: bool) {
        self.dir_rows.insert(path,DirRowMotion {
            appear_t:0.78,
            highlight_t:0.,
            offset_y:if opening {-4.}else{4.},
        });
    }

    pub fn mark_lazy_loaded(&mut self, paths: &[PathBuf]) {
        for path in paths {
            self.dir_rows.entry(path.clone()).or_insert(DirRowMotion {
                appear_t: 0.3,
                highlight_t: 0.0,
                offset_y:0.,
            });
        }
    }

    pub fn mark_dir_changed(&mut self, first_paths: &[PathBuf]) {
        self.dir_rows.clear();
        self.mark_lazy_loaded(first_paths);
    }

    pub fn reset_sidebar_reveal(&mut self, first_paths: &[PathBuf]) {
        self.quota_bar_values.clear();
        self.disk_bar_value = 0.0;
        self.mark_lazy_loaded(first_paths);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_sidebar(
        &mut self,
        dt: f32,
        expanded: bool,
        focused_agent: AgentKind,
        quota_windows: &[u8],
        target_quota_h: f32,
        target_disk_pct: Option<u8>,
        target_scroll: usize,
        visible_paths: &[PathBuf],
    ) -> bool {
        if !self.enabled {
            return false;
        }
        let mut active = false;

        if expanded && !self.was_sidebar_expanded {
            self.reset_sidebar_reveal(visible_paths);
            active = true;
        }
        self.was_sidebar_expanded = expanded;

        if focused_agent.is_agent() {
            if self.last_quota_agent != Some(focused_agent) {
                self.quota_bar_values.retain(|(ag, _), _| *ag != focused_agent);
                self.last_quota_agent = Some(focused_agent);
                active = true;
            }
        } else {
            self.last_quota_agent = None;
        }

        if expanded {
            let win_count = quota_windows.len();
            self.quota_bar_values
                .retain(|(ag, idx), _| *ag != focused_agent || *idx < win_count);

            if focused_agent.is_agent() {
                for (idx, &pct) in quota_windows.iter().enumerate() {
                    let target = (pct as f32).clamp(0.0, 100.0);
                    let entry = self
                        .quota_bar_values
                        .entry((focused_agent, idx))
                        .or_insert(0.0);
                    if (*entry - target).abs() < 0.15 {
                        *entry = target;
                    } else {
                        *entry = damp(*entry, target, 8.5, dt);
                        active = true;
                    }
                }
            }

            if target_quota_h > 0.0 {
                if self.quota_card_height_anim <= 0.0 {
                    self.quota_card_height_anim = target_quota_h;
                } else if (self.quota_card_height_anim - target_quota_h).abs() < 0.5 {
                    self.quota_card_height_anim = target_quota_h;
                } else {
                    self.quota_card_height_anim =
                        damp(self.quota_card_height_anim, target_quota_h, 14.0, dt);
                    active = true;
                }
            } else {
                self.quota_card_height_anim = 0.0;
            }

            if let Some(dp) = target_disk_pct {
                let target = (dp as f32).clamp(0.0, 100.0);
                if (self.disk_bar_value - target).abs() < 0.15 {
                    self.disk_bar_value = target;
                } else {
                    self.disk_bar_value = damp(self.disk_bar_value, target, 8.5, dt);
                    active = true;
                }
            }

            let starget = target_scroll as f32;
            if (self.sidebar_scroll_visual - starget).abs() < 0.01 {
                self.sidebar_scroll_visual = starget;
            } else {
                self.sidebar_scroll_visual = damp(self.sidebar_scroll_visual, starget, 18.0, dt);
                active = true;
            }

            let mut settled_keys = Vec::new();
            for (path, row) in &mut self.dir_rows {
                if (1.0 - row.appear_t).abs() < 0.008 {
                    row.appear_t = 1.0;
                } else {
                    row.appear_t = damp(row.appear_t, 1.0, 12.0, dt);
                    active = true;
                }
                row.offset_y = damp(row.offset_y,0.,25.,dt);
                if row.highlight_t > 0.01 {
                    row.highlight_t = (row.highlight_t - dt * 1.65).max(0.0);
                    if row.highlight_t > 0.0 {
                        active = true;
                    }
                } else {
                    row.highlight_t = 0.0;
                }
                if row.appear_t == 1.0 && row.highlight_t == 0.0 {
                    settled_keys.push(path.clone());
                }
            }
            for k in settled_keys {
                self.dir_rows.remove(&k);
            }
        }

        active
    }

    pub fn reset_workspace(&mut self) {
        self.last_workspace = None;
    }

    // Seed both sides from the displayed rectangle, including a partially
    // completed split. Equal damping keeps the shared edge and gap together.
    fn begin_split(&mut self, targets: &HashMap<PaneId, [f32; 4]>) -> bool {
        if targets.len() != self.last_targets.len() + 1 { return false; }
        let mut added = targets.keys().filter(|id| !self.last_targets.contains_key(id));
        let Some(&new) = added.next() else { return false };
        if added.next().is_some() { return false; }
        let birth = targets[&new];
        for (&id, &old) in &self.last_targets {
            let Some(sibling) = targets.get(&id) else { continue };
            if *sibling == old { continue; }
            for axis in 0..2 {
                let cross = 1 - axis;
                let size = axis + 2;
                if [cross, cross + 2].iter().any(|&i| old[i] != birth[i] || old[i] != sibling[i])
                    || old[axis] != birth[axis].min(sibling[axis])
                    || (old[size] - birth[size] - sibling[size] - PANE_GAP).abs() > 0.01
                {
                    continue;
                }
                let Some(anchor) = self.panes.get_mut(&id) else { return false };
                let mut initial = anchor.rect;
                let extent = initial[size];
                if extent < PANE_GAP + 4. { return false; }
                initial[size] = (birth[size] * 0.12).min(extent * 0.25);
                anchor.rect[size] -= initial[size] + PANE_GAP;
                if birth[axis] < sibling[axis] {
                    anchor.rect[axis] += initial[size] + PANE_GAP;
                } else {
                    initial[axis] += extent - initial[size];
                }
                self.panes.insert(new, PaneVisualState {
                    rect: initial, focus_t: 0., appear_t: 0., stack_slide_y: 0., z_boost: 0.,
                });
                return true;
            }
        }
        false
    }

    pub fn step_workspace(
        &mut self,
        dt: f32,
        snap_immediately: bool,
        layout: &LayoutTree,
        snap: &LayoutSnapshot,
        registry: &PaneRegistry,
        ws: [f32; 4],
    ) -> bool {
        if !self.enabled {
            self.last_workspace=Some(ws);
            return false;
        }
        let mut active = false;

        let target_rects: HashMap<PaneId, [f32; 4]> = snap
            .visible_panes
            .iter()
            .map(|(pid, n)| (*pid, norm_to_rect(*n, ws)))
            .collect();

        self.drop_slot = self.lifted.and_then(|_| target_rects.get(&layout.focused).copied());

        // Window resizing and divider dragging track the pointer directly.
        // Growing a single tile and reclaiming a closed tile animate in place.
        let reflow = self.last_pane_count != snap.all_rects.len();
        let snap_rects = snap_immediately || self.last_workspace != Some(ws);
        if !snap_rects && reflow && target_rects.len() > self.last_targets.len() {
            // A grid changing several rows at once has no single dividing edge.
            if !self.begin_split(&target_rects) {
                for (id, state) in &mut self.panes {
                    if let Some(rect) = target_rects.get(id) { state.rect = *rect; }
                }
            }
        }
        self.moving_edges = false;
        self.last_workspace = Some(ws);
        self.last_pane_count = snap.all_rects.len();
        if snap_rects {
            self.ghosts.clear();
        }

        // Switching a stack page reuses the visible tile. Only the terminal
        // content slides. The frame and the other headers must stay opaque.
        let mut live_stacks = HashSet::new();
        for sb in &snap.stack_bars {
            live_stacks.insert(sb.panes.clone());
            let previous = self.stack_active_panes.insert(sb.panes.clone(), sb.active_idx);
            let Some(prev) = previous.filter(|&p| p != sb.active_idx) else { continue };
            let (old, new) = (sb.panes[prev], sb.panes[sb.active_idx]);
            if !target_rects.contains_key(&new) { continue; }
            if let Some(mut tile) = self.panes.remove(&old) {
                self.last_known_rects.insert(old, tile.rect);
                tile.appear_t = 1.;
                tile.stack_slide_y = if sb.active_idx > prev { 12. } else { -12. };
                self.panes.insert(new, tile);
            }
        }
        self.stack_active_panes.retain(|k, _| live_stacks.contains(k));

        // 1. 消失的可见面板 → 保存坐标并生成平滑退场 Ghost（合入 Stack 时滑向目标容器）
        let disappearing: Vec<PaneId> = self
            .panes
            .keys()
            .copied()
            .filter(|pid| !target_rects.contains_key(pid))
            .collect();
        for pid in disappearing {
            if let Some(old_state) = self.panes.remove(&pid) {
                self.last_known_rects.insert(pid, old_state.rect);
                if !snap_rects {
                    let target_rect = if layout.zoomed.is_none() {
                        snap.all_rects
                            .get(&pid)
                            .map(|nr| norm_to_rect(*nr, ws))
                            .unwrap_or_else(|| inset_rect(old_state.rect, 0.94))
                    } else {
                        inset_rect(old_state.rect, 0.94)
                    };
                    let rec = registry.get(pid);
                    let agent = rec.map(|r| r.agent).unwrap_or(AgentKind::Shell);
                    let title = rec
                        .map(|r| r.display_title().to_string())
                        .unwrap_or_default();
                    self.ghosts.push(GhostPaneState {
                        id: pid,
                        agent,
                        title,
                        rect: old_state.rect,
                        target_rect,
                        alpha: 0.72 * old_state.appear_t,
                    });
                    if self.ghosts.len() > 6 {
                        let drop_n = self.ghosts.len() - 6;
                        self.ghosts.drain(0..drop_n);
                    }
                    active = true;
                }
            }
        }

        // 2. 推进退场 Ghost
        for g in &mut self.ghosts {
            for i in 0..4 {
                g.rect[i] = damp(g.rect[i], g.target_rect[i], 16.0, dt);
            }
            g.alpha = (g.alpha - dt * 5.8).max(0.0);
        }
        self.ghosts.retain(|g| g.alpha >= 0.02 && !target_rects.contains_key(&g.id));
        if !self.ghosts.is_empty() {
            active = true;
        }

        // 4. 更新或新建可见面板视觉状态（Swap / Split / Zoom / Focus / Stack）
        for (&pid, &target) in &target_rects {
            let focus_target = if pid == layout.focused { 1.0 } else { 0.0 };
            if let Some(state) = self.panes.get_mut(&pid) {
                if self.lifted.is_some() && pid == layout.focused {
                    state.rect = inset_rect(target, 0.94);
                    state.z_boost = 1.0;
                    state.stack_slide_y = 0.0;
                } else if snap_rects {
                    state.rect = target;
                    state.z_boost = 0.0;
                    state.stack_slide_y = 0.0;
                } else {
                    let max_delta = (0..4)
                        .map(|i| (state.rect[i] - target[i]).abs())
                        .fold(0.0_f32, f32::max);
                    if max_delta > 24.0 && pid == layout.focused {
                        state.z_boost = 1.0;
                    }
                    if max_delta < 0.5 {
                        state.rect = target;
                        if state.z_boost < 0.02 {
                            state.z_boost = 0.0;
                        } else {
                            state.z_boost = damp(state.z_boost, 0.0, 34.0, dt);
                            active = true;
                        }
                    } else {
                        self.moving_edges = true;
                        for i in 0..4 {
                            state.rect[i] = damp(state.rect[i], target[i], 26.0, dt.min(0.020));
                        }
                        if pid != layout.focused || max_delta <= 24.0 {
                            state.z_boost = damp(state.z_boost, 0.0, 34.0, dt);
                        }
                        active = true;
                    }
                }

                if (state.focus_t - focus_target).abs() < 0.005 {
                    state.focus_t = focus_target;
                } else {
                    state.focus_t = damp(state.focus_t, focus_target, 38.0, dt);
                    active = true;
                }

                if (1.0 - state.appear_t).abs() < 0.008 {
                    state.appear_t = 1.0;
                } else {
                    state.appear_t = damp(state.appear_t, 1.0, 30.0, dt);
                    active = true;
                }

                if state.stack_slide_y.abs() < 0.4 {
                    state.stack_slide_y = 0.0;
                } else {
                    state.stack_slide_y = damp(state.stack_slide_y, 0.0, 30.0, dt);
                    active = true;
                }

                self.last_known_rects.insert(pid, state.rect);
            } else {
                let (init_rect, init_appear, init_slide): ([f32; 4], f32, f32) =
                    if reflow {
                        (target, if snap_rects { 1.0 } else { 0.0 }, 0.0)
                    } else if let Some(prev_rect) = self.last_known_rects.get(&pid).copied() {
                        if snap_rects {
                            (target, 1.0, 0.0)
                        } else {
                            (prev_rect, 0.0, 0.0)
                        }
                    } else if snap_rects {
                        (target, 1.0, 0.0)
                    } else {
                        (inset_rect(target, 0.92), 0.0, 0.0)
                    };

                let init_focus = if snap_rects {
                    focus_target
                } else {
                    0.0
                };
                if !snap_rects
                    && (init_rect != target
                        || (1.0 - init_appear).abs() >= 0.008
                        || init_slide.abs() >= 0.4
                        || (focus_target - init_focus).abs() >= 0.005)
                {
                    active = true;
                }
                let st = PaneVisualState {
                    rect: init_rect,
                    focus_t: init_focus,
                    appear_t: init_appear,
                    stack_slide_y: init_slide,
                    z_boost: 0.0,
                };
                self.last_known_rects.insert(pid, st.rect);
                self.panes.insert(pid, st);
            }
        }

        self.last_targets = target_rects;
        // 5. 清理已从布局树永久关闭的面板记录
        self.last_known_rects.retain(|pid, _| layout.contains(*pid));

        active
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nlsh_core::{Dir, SpawnLayout, UiOp};

    #[test]
    fn split_and_restore_align_on_the_first_frame() {
        let mut motion = MotionState { enabled: true, ..Default::default() };
        let mut layout = LayoutTree::new();
        let registry = PaneRegistry::new();
        let ws = [264., 38., 1092.5, 752.5];
        motion.step_workspace(0.016, false, &layout, &layout.snapshot(), &registry, ws);
        let right = layout.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        motion.step_workspace(0.016, false, &layout, &layout.snapshot(), &registry, ws);
        let left_rect = motion.panes[&PaneId(1)].rect;
        let right_rect = motion.panes[&right].rect;
        assert!(right_rect[2] < 538. && left_rect[2] > 538.);
        assert_eq!(right_rect[0] - left_rect[0] - left_rect[2], PANE_GAP);
        assert_eq!(right_rect[1] + right_rect[3], 786.5);
        assert_eq!(right_rect[0] + right_rect[2], 1352.5);
        motion.panes.get_mut(&right).unwrap().rect[3] -= 16.;
        motion.reset_workspace();
        motion.step_workspace(0.016, false, &layout, &layout.snapshot(), &registry, ws);
        let settled = norm_to_rect(layout.snapshot().all_rects[&right], ws);
        assert_eq!(motion.panes[&right].rect, settled);
    }

    #[test]
    fn interrupted_splits_keep_gaps_and_close_fills_progressively() {
        let mut motion = MotionState { enabled: true, ..Default::default() };
        let mut t = LayoutTree::new();
        let reg = PaneRegistry::new();
        let ws = [0., 0., 1191., 807.];
        let step = |m: &mut MotionState, t: &LayoutTree| {
            m.step_workspace(0.010, false, t, &t.snapshot(), &reg, ws)
        };
        step(&mut motion, &t);
        let b = t.apply_spawn(SpawnLayout::Split, None, None, None);
        step(&mut motion, &t);
        let c = t.apply_spawn(SpawnLayout::Split, None, None, None);
        for _ in 0..6 {
            step(&mut motion, &t);
            let a = motion.panes[&PaneId(1)].rect;
            let top = motion.panes[&b].rect;
            let bottom = motion.panes[&c].rect;
            assert!((top[0] - a[0] - a[2] - PANE_GAP).abs() < 0.01);
            assert!((top[0] - bottom[0]).abs() < 0.01);
            assert!((bottom[1] - top[1] - top[3] - PANE_GAP).abs() < 0.01);
        }
        let before = motion.panes[&b].rect[3];
        t.apply_ui(c, UiOp::Close, None, None, None, None).unwrap();
        step(&mut motion, &t);
        let after = motion.panes[&b].rect[3];
        assert!(after > before && after < ws[3] - PANE_GAP);
        for _ in 0..60 { step(&mut motion, &t); }
        assert!(!motion.moving_edges);
        assert_eq!(motion.panes[&b].rect[3], ws[3] - PANE_GAP);
    }

    #[test]
    fn swap_animation_glides_both_panes_and_converges() {
        let mut motion = MotionState {
            enabled: true,
            ..Default::default()
        };
        let mut layout = LayoutTree::new();
        let p2 = layout.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        let registry = PaneRegistry::new();
        let ws = [260.0, 40.0, 1000.0, 700.0];

        // 首帧因窗口从 (0,0) -> (1360,840) 自动稳态吸附
        let snap1 = layout.snapshot();
        motion.step_workspace(0.016, false, &layout, &snap1, &registry, ws);
        let p1_before_x = motion.panes[&PaneId(1)].rect[0];
        let p2_before_x = motion.panes[&p2].rect[0];
        assert!(p2_before_x > p1_before_x + 300.0);

        // Swap 两面板
        layout
            .apply_ui(PaneId(1), UiOp::Swap, Some(p2), None, None, None)
            .unwrap();
        let snap2 = layout.snapshot();
        let active = motion.step_workspace(
            0.016,
            false,
            &layout,
            &snap2,
            &registry,
            ws,
        );
        assert!(active);
        let p1_mid_x = motion.panes[&PaneId(1)].rect[0];
        let p2_mid_x = motion.panes[&p2].rect[0];
        assert!(p1_mid_x > p1_before_x && p1_mid_x < p2_before_x);
        assert!(p2_mid_x < p2_before_x && p2_mid_x > p1_before_x);

        // 推进足够帧数后收敛
        let mut still = true;
        for _ in 0..80 {
            still = motion.step_workspace(
                0.016,
                false,
                &layout,
                &snap2,
                &registry,
                ws,
            );
        }
        assert!(!still);
        assert!((motion.panes[&PaneId(1)].rect[0] - p2_before_x).abs() < 1.0);
        assert!((motion.panes[&p2].rect[0] - p1_before_x).abs() < 1.0);
    }

    #[test]
    fn stack_tab_switch_slides_content_without_fading_the_container() {
        let mut motion = MotionState {
            enabled: true,
            ..Default::default()
        };
        let mut layout = LayoutTree::new();
        let p2 = layout.apply_spawn(SpawnLayout::Stack, None, None, Some(PaneId(1)));
        let _ = layout.apply_ui(PaneId(1), UiOp::Focus, None, None, None, None);
        let registry = PaneRegistry::new();
        let ws = [260.0, 40.0, 1000.0, 700.0];

        let snap1 = layout.snapshot();
        motion.step_workspace(0.016, false, &layout, &snap1, &registry, ws);
        assert!(motion.panes.contains_key(&PaneId(1)));

        // 从 Stack 页 0 (p1) 切到页 1 (p2)
        let _ = layout.apply_ui(p2, UiOp::Focus, None, None, None, None);
        let snap2 = layout.snapshot();
        let active = motion.step_workspace(
            0.016,
            false,
            &layout,
            &snap2,
            &registry,
            ws,
        );
        assert!(active);
        assert!(motion.ghosts.is_empty());
        assert_eq!(motion.panes[&p2].appear_t, 1.);
        assert!(motion.panes[&p2].stack_slide_y > 0.);

        // No animation work remains once the page settles.
        let mut s_active = true;
        for _ in 0..60 {
            s_active = motion.step_workspace(
                0.016,
                false,
                &layout,
                &snap2,
                &registry,
                ws,
            );
        }
        assert!(!s_active);
        assert!(motion.ghosts.is_empty());
        assert_eq!(motion.panes[&p2].stack_slide_y, 0.0);
    }

    #[test]
    fn zoom_and_unzoom_animate_smoothly() {
        let mut motion = MotionState {
            enabled: true,
            ..Default::default()
        };
        let mut layout = LayoutTree::new();
        let _p2 = layout.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        let _ = layout.apply_ui(PaneId(1), UiOp::Focus, None, None, None, None);
        let registry = PaneRegistry::new();
        let ws = [260.0, 40.0, 1000.0, 700.0];

        let snap_split = layout.snapshot();
        motion.step_workspace(0.016, false, &layout, &snap_split, &registry, ws);
        let half_w = motion.panes[&PaneId(1)].rect[2];

        // Zoom p1
        let _ = layout.apply_ui(PaneId(1), UiOp::Zoom, None, None, None, None);
        let snap_zoom = layout.snapshot();
        motion.step_workspace(0.016, false, &layout, &snap_zoom, &registry, ws);
        let mid_w = motion.panes[&PaneId(1)].rect[2];
        assert!(mid_w > half_w && mid_w < 990.0);

        for _ in 0..80 {
            motion.step_workspace(0.016, false, &layout, &snap_zoom, &registry, ws);
        }
        let full_w = motion.panes[&PaneId(1)].rect[2];
        assert!(full_w > 985.0);

        // Unzoom 恢复原尺寸
        let _ = layout.apply_ui(PaneId(1), UiOp::Unzoom, None, None, None, None);
        let snap_unzoom = layout.snapshot();
        motion.step_workspace(0.016, false, &layout, &snap_unzoom, &registry, ws);
        let unzoom_mid_w = motion.panes[&PaneId(1)].rect[2];
        assert!(unzoom_mid_w < full_w && unzoom_mid_w > half_w);
    }

    #[test]
    fn sidebar_expand_and_agent_switch_ramp_quota_and_disk_from_zero() {
        let mut motion = MotionState {
            enabled: true,
            was_sidebar_expanded: false,
            disk_bar_value: 21.0,
            ..Default::default()
        };
        let p = vec![PathBuf::from("Cargo.toml")];

        // 收起 -> 展开时重置并从 0 开始涨
        let active = motion.step_sidebar(
            0.016,
            true,
            AgentKind::Claude,
            &[45, 28],
            104.0,
            Some(21),
            0,
            &p,
        );
        assert!(active);
        let d0 = motion.quota_bar_display(AgentKind::Claude, 0, 45);
        assert!(d0 > 0.0 && d0 < 20.0, "d0={d0}");
        let disk0 = motion.disk_bar_display(21);
        assert!(disk0 > 0.0 && disk0 < 10.0, "disk0={disk0}");

        for _ in 0..80 {
            motion.step_sidebar(
                0.016,
                true,
                AgentKind::Claude,
                &[45, 28],
                104.0,
                Some(21),
                0,
                &p,
            );
        }
        assert!((motion.quota_bar_display(AgentKind::Claude, 0, 45) - 45.0).abs() < 0.2);
        assert!((motion.disk_bar_display(21) - 21.0).abs() < 0.2);

        // 切到 Codex 时 Codex 条也从 0 起步
        motion.step_sidebar(
            0.016,
            true,
            AgentKind::Codex,
            &[60],
            74.0,
            Some(21),
            0,
            &p,
        );
        let codex0 = motion.quota_bar_display(AgentKind::Codex, 0, 60);
        assert!(codex0 > 0.0 && codex0 < 25.0, "codex0={codex0}");
    }

    #[test]
    fn only_new_file_icons_brighten_and_fade() {
        let mut motion = MotionState {
            enabled: true,
            was_sidebar_expanded: true,
            ..Default::default()
        };
        let p_new = PathBuf::from("/tmp/new_file.txt");
        let p_old = PathBuf::from("/tmp/old_file.txt");
        motion.mark_dir_added(p_new.clone());
        motion.mark_lazy_loaded(std::slice::from_ref(&p_old));

        let active = motion.step_sidebar(0.016, true, AgentKind::Shell, &[], 0.0, Some(20), 0, &[]);
        assert!(active);
        assert!(motion.dir_rows[&p_new].appear_t > 0.0 && motion.dir_rows[&p_new].appear_t < 1.0);
        assert_eq!(motion.dir_rows[&p_old].highlight_t, 0.0);
        assert!(motion.dir_rows[&p_new].highlight_t > 0.0);

        for _ in 0..80 {
            motion.step_sidebar(0.016, true, AgentKind::Shell, &[], 0.0, Some(20), 0, &[]);
        }
        assert!(motion.dir_rows.is_empty());
    }
}
