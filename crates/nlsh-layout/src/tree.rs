use anyhow::{bail, Result};
use nlsh_core::{Axis, Dir, NormalizedRect, PaneId, Region, SpawnLayout, Step, UiOp};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
#[derive(serde::Serialize, serde::Deserialize)]
pub enum LayoutNode {
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<LayoutNode>,
        second: Box<LayoutNode>,
    },
    Stack {
        panes: Vec<PaneId>,
        active_idx: usize,
    },
    Leaf(PaneId),
}

#[derive(Debug, Clone)]
pub struct StackBarInfo {
    pub container_rect: NormalizedRect,
    pub panes: Vec<PaneId>,
    pub active_idx: usize,
}

#[derive(Debug, Clone)]
pub struct DividerInfo {
    pub path: Vec<bool>,
    pub axis: Axis,
    pub split_rect: NormalizedRect,
    pub ratio: f32,
}

#[derive(Debug, Clone, Default)]
pub struct LayoutSnapshot {
    pub visible_panes: Vec<(PaneId, NormalizedRect)>,
    pub all_rects: HashMap<PaneId, NormalizedRect>,
    pub stack_bars: Vec<StackBarInfo>,
    pub dividers: Vec<DividerInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiOutcome {
    pub summary: String,
    pub spawned: Option<PaneId>,
    pub closed: Option<PaneId>,
}

#[derive(Debug, Clone)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct LayoutTree {
    pub root: LayoutNode,
    pub focused: PaneId,
    pub zoomed: Option<PaneId>,
    pub hidden: Vec<PaneId>,
    pub(crate) previous: Option<PaneId>,
    #[serde(default)]
    pub(crate) history: Vec<PaneId>,
    #[serde(default)]
    pub(crate) preset: Option<crate::Preset>,
    #[serde(skip)]
    min_tile: [f32; 2],
    #[serde(skip)]
    pub(crate) timeline: std::sync::Arc<crate::history::Timeline>,
    pub(crate) next_id: u32,
}

impl Default for LayoutTree {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutTree {
    pub fn new() -> Self {
        Self {
            root: LayoutNode::Leaf(PaneId(1)),
            focused: PaneId(1),
            zoomed: None,
            hidden: vec![],
            previous: None,
            history: vec![],
            preset: Some(crate::Preset::Spiral),
            min_tile: [0.; 2],
            timeline: Default::default(),
            next_id: 2,
        }
    }

    pub fn alloc_id(&mut self) -> PaneId {
        let id = PaneId(self.next_id);
        self.next_id += 1;
        id
    }

    fn focus(&mut self, pane: PaneId) {
        if self.focused != pane {
            self.history.retain(|&id| id != self.focused && id != pane);
            self.history.push(self.focused);
            self.previous = Some(self.focused);
            self.focused = pane;
        }
    }

    pub fn previous_focus(&self) -> Option<PaneId> {
        self.previous.filter(|id| *id != self.focused && self.contains(*id))
    }

    // Manual close, hide, and PTY exit share the same return target.
    fn focus_after_removal(&mut self, removed: PaneId) {
        self.history.retain(|&id| id != removed);
        self.reapply_preset();
        if self.focused != removed {
            return;
        }
        self.zoomed = None;
        let destination = self.previous_focus()
            .filter(|id| !self.hidden.contains(id))
            .or_else(|| self.history.iter().rev().copied().find(|&id| node_contains(&self.root, id)))
            .unwrap_or_else(|| self.snapshot().visible_panes[0].0);
        self.history.retain(|&id| id != destination);
        activate_in_stack(&mut self.root, destination);
        self.focused = destination;
        self.previous = self.hidden.contains(&removed).then_some(removed);
    }

    pub fn all_panes(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        collect_panes(&self.root, &mut out);
        out.extend_from_slice(&self.hidden);
        out
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.hidden.contains(&id) || node_contains(&self.root, id)
    }

    pub fn pane_count(&self) -> usize {
        self.all_panes().len()
    }

    pub fn unzoomed_snapshot(&self) -> LayoutSnapshot {
        let mut snap = LayoutSnapshot::default();
        let mut path = Vec::new();
        walk_rect(&self.root, NormalizedRect::full(), &mut path, &mut snap);
        snap
    }

    pub fn snapshot(&self) -> LayoutSnapshot {
        let mut snap = self.unzoomed_snapshot();
        if let Some(z) = self.zoomed {
            if self.contains(z) {
                snap.visible_panes = vec![(z, NormalizedRect::full())];
                // Zoom changes visibility, not membership. Keep the underlying
                // stack order for keyboard navigation, animations and agents.
                snap.dividers.clear();
            }
        }
        snap
    }

    pub fn all_rects(&self) -> HashMap<PaneId, NormalizedRect> {
        self.unzoomed_snapshot().all_rects
    }

    pub fn nearest_pane(&self, region: Region, exclude: Option<PaneId>) -> Option<PaneId> {
        let (tx, ty) = region.target_center();
        let rects = self.all_rects();
        rects
            .into_iter()
            .filter(|(id, _)| Some(*id) != exclude)
            .min_by(|(id_a, ra), (id_b, rb)| {
                ra.distance_sq(tx, ty)
                    .total_cmp(&rb.distance_sq(tx, ty))
                    .then_with(|| id_a.cmp(id_b))
            })
            .map(|(id, _)| id)
    }

    // Follow the lower-right branch even if focus or zoom moved elsewhere.
    fn auto_split(&self) -> (PaneId, Dir) {
        let mut node = &self.root;
        let mut dir = Dir::Right;
        loop {
            match node {
                LayoutNode::Split { axis, second, .. } => {
                    dir = match axis {
                        Axis::Vertical => Dir::Down,
                        Axis::Horizontal => Dir::Right,
                    };
                    node = second;
                }
                LayoutNode::Leaf(id) => return (*id, dir),
                LayoutNode::Stack { panes, active_idx } => {
                    return (panes.get(*active_idx).copied().unwrap_or(self.focused), dir);
                }
            }
        }
    }

    // Logical fractions of the workspace, refreshed by the view and never archived.
    pub fn set_min_tile(&mut self, width: f32, height: f32) {
        self.min_tile = [width, height];
    }

    pub fn custom_layout(&mut self) {
        self.preset = None;
    }

    fn insert_auto(&mut self, id: PaneId) {
        let (anchor, dir) = self.auto_split();
        let old = self.root.clone();
        split_pane(&mut self.root, anchor, id, dir.axis(), true);
        self.reapply_preset();
        let [w, h] = self.min_tile;
        if w > 0. || h > 0. {
            let snap = self.unzoomed_snapshot();
            // With a preset all groups may shrink. A custom split only affects its own branch.
            if snap.visible_panes.iter().any(|(pid, r)| {
                (self.preset.is_some() || *pid == id) && (r.w < w || r.h < h)
            }) {
                self.root = old;
                stack_pane_into(&mut self.root, anchor, id);
            }
        }
    }

    pub fn apply_spawn(
        &mut self,
        layout: SpawnLayout,
        dir: Option<Dir>,
        region: Option<Region>,
        target: Option<PaneId>,
    ) -> PaneId {
        if let Some(id) = target.filter(|id| self.hidden.contains(id)) {
            self.reveal(id);
        }
        match layout {
            SpawnLayout::Current => {
                let pane = target
                    .filter(|t| self.contains(*t))
                    .unwrap_or(self.focused);
                activate_in_stack(&mut self.root, pane);
                self.focus(pane);
                if self.zoomed.is_some() {
                    self.zoomed = Some(pane);
                }
                pane
            }
            SpawnLayout::Stack => {
                self.zoomed = None;
                let new_id = self.alloc_id();
                let anchor = target
                    .filter(|t| self.contains(*t))
                    .or_else(|| region.and_then(|r| self.nearest_pane(r, None)))
                    .unwrap_or(self.focused);
                if !stack_pane_into(&mut self.root, anchor, new_id) {
                    // Fallback: split right
                    split_pane(&mut self.root, anchor, new_id, Axis::Vertical, true);
                }
                self.focus(new_id);
                new_id
            }
            SpawnLayout::Split => {
                self.zoomed = None;
                let new_id = self.alloc_id();
                if target.is_none() && dir.is_none() && region.is_none() {
                    self.insert_auto(new_id);
                    self.focus(new_id);
                    return new_id;
                }
                self.custom_layout();
                let anchor = target
                    .filter(|t| self.contains(*t))
                    .or_else(|| region.and_then(|r| self.nearest_pane(r, None)))
                    .unwrap_or(self.focused);
                let (axis, new_second) = if let Some(d) = dir {
                    (d.axis(), d.is_second_side())
                } else if let Some(r) = region {
                    r.split_side()
                } else {
                    (Axis::Vertical, true)
                };
                split_pane(&mut self.root, anchor, new_id, axis, new_second);
                self.focus(new_id);
                new_id
            }
        }
    }

    fn reveal(&mut self, id: PaneId) {
        if let Some(i) = self.hidden.iter().position(|p| *p == id) {
            self.hidden.remove(i);
            self.insert_auto(id);
            // Revealing a pane as an anchor must not silently switch the
            // active tab. Focus/Show/Zoom explicitly activate their targets.
            activate_in_stack(&mut self.root, self.focused);
            self.zoomed = None;
        }
    }

    pub fn apply_ui(
        &mut self,
        pane: PaneId,
        op: UiOp,
        target: Option<PaneId>,
        region: Option<Region>,
        dir: Option<Dir>,
        step: Option<Step>,
    ) -> Result<UiOutcome> {
        if !self.contains(pane) {
            bail!("面板 {pane} 不存在");
        }
        if let Some(t) = target {
            if !self.contains(t) { bail!("目标面板不存在"); }
            if self.hidden.contains(&t) { bail!("目标面板已隐藏，请先调出"); }
        }
        let was_zoomed = self.zoomed.is_some();
        // Global operations (notably Unzoom) must leave hidden sessions alone.
        if self.hidden.contains(&pane) && matches!(op,
            UiOp::Focus | UiOp::Show | UiOp::Zoom | UiOp::Split |
            UiOp::Resize | UiOp::Dock | UiOp::Stack | UiOp::Swap)
        {
            self.reveal(pane);
        }
        match op {
            UiOp::SidebarOn | UiOp::SidebarOff | UiOp::Files | UiOp::Git | UiOp::Notices |
            UiOp::Mute | UiOp::Unmute | UiOp::ReadAll | UiOp::Picker => {
                Ok(UiOutcome { summary: String::new(), spawned: None, closed: None })
            }
            UiOp::Rows | UiOp::Columns | UiOp::Grid | UiOp::MainStack | UiOp::Spiral => {
                self.arrange(match op {
                    UiOp::Rows => crate::Preset::Rows,
                    UiOp::Columns => crate::Preset::Columns,
                    UiOp::Grid => crate::Preset::Grid,
                    UiOp::MainStack => crate::Preset::Main,
                    _ => crate::Preset::Spiral,
                });
                Ok(UiOutcome {summary:"已重新排列面板".into(),spawned:None,closed:None})
            }
            UiOp::Hide => {
                if !self.hidden.contains(&pane) {
                    if !remove_pane(&mut self.root, pane) {bail!("需保留一个可见面板");}
                    self.hidden.push(pane);
                    self.focus_after_removal(pane);
                }
                Ok(UiOutcome {summary:format!("已隐藏 {pane}，任务继续运行"),spawned:None,closed:None})
            }
            UiOp::Focus | UiOp::Show => {
                activate_in_stack(&mut self.root, pane);
                self.focus(pane);
                if was_zoomed {
                    self.zoomed = Some(pane);
                }
                Ok(UiOutcome {
                    summary: format!("聚焦面板 {pane}"),
                    spawned: None,
                    closed: None,
                })
            }
            UiOp::Zoom => {
                activate_in_stack(&mut self.root, pane);
                self.focus(pane);
                self.zoomed = Some(pane);
                Ok(UiOutcome {
                    summary: format!("放大面板 {pane}"),
                    spawned: None,
                    closed: None,
                })
            }
            UiOp::Unzoom => {
                self.zoomed = None;
                Ok(UiOutcome {
                    summary: "还原多面板布局".into(),
                    spawned: None,
                    closed: None,
                })
            }
            UiOp::Split => {
                let d = dir.unwrap_or(Dir::Right);
                self.zoomed = None;
                let new_id = self.alloc_id();
                self.custom_layout();
                split_pane(&mut self.root, pane, new_id, d.axis(), d.is_second_side());
                self.focus(new_id);
                Ok(UiOutcome {
                    summary: format!("在 {pane} 侧新开面板 {new_id}"),
                    spawned: Some(new_id),
                    closed: None,
                })
            }
            UiOp::Close => {
                if self.pane_count() <= 1 {
                    bail!("仅剩最后一个面板，无法关闭");
                }
                if let Some(i)=self.hidden.iter().position(|id| *id==pane) {
                    self.hidden.remove(i);
                } else {
                    if self.pane_count()-self.hidden.len()==1 {
                        if let Some(&id)=self.hidden.last(){ self.reveal(id); }
                    }
                    if !remove_pane(&mut self.root, pane) {bail!("移除面板 {pane} 失败");}
                }
                if self.zoomed == Some(pane) {
                    self.zoomed = None;
                }
                if self.previous == Some(pane) {
                    self.previous = None;
                }
                self.focus_after_removal(pane);
                self.trim_history();
                Ok(UiOutcome {
                    summary: format!("已关闭面板 {pane}"),
                    spawned: None,
                    closed: Some(pane),
                })
            }
            UiOp::Resize => {
                let d = dir.ok_or_else(|| anyhow::anyhow!("resize 缺少 dir"))?;
                let st = step.ok_or_else(|| anyhow::anyhow!("resize 缺少 step"))?;
                self.zoomed = None;
                // resize 的 h/v 表示变化方向。调整宽度移动竖直分割线，高度则移动水平分割线。
                let axis = match d {
                    Dir::H => Axis::Vertical,
                    Dir::V => Axis::Horizontal,
                    _ => d.axis(),
                };
                if !resize_pane(&mut self.root, pane, axis, st) {
                    // 若没有同轴父分割，回退到任意最近祖先分割
                    let fallback = match axis {
                        Axis::Horizontal => Axis::Vertical,
                        Axis::Vertical => Axis::Horizontal,
                    };
                    if !resize_pane(&mut self.root, pane, fallback, st) {
                        bail!("当前布局无可调整的分割容器");
                    }
                }
                self.custom_layout();
                Ok(UiOutcome {
                    summary: format!("调整面板 {pane} 尺寸"),
                    spawned: None,
                    closed: None,
                })
            }
            UiOp::Dock => {
                let reg = region.ok_or_else(|| anyhow::anyhow!("dock 缺少 region"))?;
                if self.pane_count()-self.hidden.len() <= 1 {
                    return Ok(UiOutcome {
                        summary: format!("仅单面板，无需停靠 {pane}"),
                        spawned: None,
                        closed: None,
                    });
                }
                self.zoomed = None;
                let anchor = self
                    .nearest_pane(reg, Some(pane))
                    .ok_or_else(|| anyhow::anyhow!("未找到可停靠目标区域"))?;
                self.custom_layout();
                remove_pane(&mut self.root, pane);
                let (axis, new_second) = reg.split_side();
                split_pane(&mut self.root, anchor, pane, axis, new_second);
                self.focus(pane);
                Ok(UiOutcome {
                    summary: format!("将 {pane} 停靠至{}", reg.zh_label()),
                    spawned: None,
                    closed: None,
                })
            }
            UiOp::Stack => {
                self.zoomed = None;
                let anchor = target
                    .filter(|t| *t != pane && self.contains(*t))
                    .or_else(|| region.and_then(|r| self.nearest_pane(r, Some(pane))))
                    .ok_or_else(|| anyhow::anyhow!("未找到可堆叠的目标面板"))?;
                // 如果已在同一个 Stack 中则直接激活
                if in_same_stack(&self.root, pane, anchor) {
                    activate_in_stack(&mut self.root, pane);
                    self.focus(pane);
                    return Ok(UiOutcome {
                        summary: format!("{pane} 已在目标堆叠容器中"),
                        spawned: None,
                        closed: None,
                    });
                }
                remove_pane(&mut self.root, pane);
                stack_pane_into(&mut self.root, anchor, pane);
                self.reapply_preset();
                self.focus(pane);
                Ok(UiOutcome {
                    summary: format!("将 {pane} 堆叠到 {anchor} 所在区域"),
                    spawned: None,
                    closed: None,
                })
            }
            UiOp::Swap => {
                let tgt = target.ok_or_else(|| anyhow::anyhow!("swap 缺少 target"))?;
                if !self.contains(tgt) {
                    bail!("目标面板 {tgt} 不存在");
                }
                if pane != tgt {
                    swap_panes(&mut self.root, pane, tgt);
                    activate_in_stack(&mut self.root, self.focused);
                }
                Ok(UiOutcome {
                    summary: format!("交换面板 {pane} 与 {tgt}"),
                    spawned: None,
                    closed: None,
                })
            }
        }
    }

    pub fn focus_direction(&mut self, dir: Dir) -> Option<PaneId> {
        let snap = self.unzoomed_snapshot();
        let cur_rect = snap
            .visible_panes
            .iter()
            .find(|(id, _)| *id == self.focused)
            .map(|(_, r)| *r)?;
        let (cx, cy) = cur_rect.center();
        let best = snap
            .visible_panes
            .iter()
            .filter(|(id, _)| *id != self.focused)
            .filter(|(_, r)| {
                let (nx, ny) = r.center();
                match dir {
                    Dir::Left => nx < cx - 0.01,
                    Dir::Right | Dir::V => nx > cx + 0.01,
                    Dir::Up => ny < cy - 0.01,
                    Dir::Down | Dir::H => ny > cy + 0.01,
                }
            })
            .min_by(|(_, a), (_, b)| {
                let (ax, ay) = a.center();
                let (bx, by) = b.center();
                let da = (ax - cx).powi(2) + (ay - cy).powi(2);
                let db = (bx - cx).powi(2) + (by - cy).powi(2);
                da.total_cmp(&db)
            })
            .map(|(id, _)| *id);
        if let Some(id) = best {
            self.focus(id);
            if self.zoomed.is_some() { self.zoomed = Some(id); }
        }
        best
    }

    pub fn set_split_ratio(&mut self, path: &[bool], ratio: f32) -> bool {
        let changed = set_ratio_at_path(&mut self.root, path, ratio.clamp(0.15, 0.85));
        if changed { self.custom_layout(); }
        changed
    }

    pub fn cycle_stack_tab(&mut self, container_pane: PaneId, next_idx: usize) -> Option<PaneId> {
        let switched = set_stack_idx(&mut self.root, container_pane, next_idx)?;
        self.focus(switched);
        if self.zoomed.is_some() { self.zoomed = Some(switched); }
        Some(switched)
    }
}

fn collect_panes(node: &LayoutNode, out: &mut Vec<PaneId>) {
    match node {
        LayoutNode::Leaf(id) => out.push(*id),
        LayoutNode::Stack { panes, .. } => out.extend_from_slice(panes),
        LayoutNode::Split { first, second, .. } => {
            collect_panes(first, out);
            collect_panes(second, out);
        }
    }
}

fn node_contains(node: &LayoutNode, target: PaneId) -> bool {
    match node {
        LayoutNode::Leaf(id) => *id == target,
        LayoutNode::Stack { panes, .. } => panes.contains(&target),
        LayoutNode::Split { first, second, .. } => {
            node_contains(first, target) || node_contains(second, target)
        }
    }
}

fn in_same_stack(node: &LayoutNode, a: PaneId, b: PaneId) -> bool {
    match node {
        LayoutNode::Leaf(_) => false,
        LayoutNode::Stack { panes, .. } => panes.contains(&a) && panes.contains(&b),
        LayoutNode::Split { first, second, .. } => {
            in_same_stack(first, a, b) || in_same_stack(second, a, b)
        }
    }
}

fn walk_rect(
    node: &LayoutNode,
    rect: NormalizedRect,
    path: &mut Vec<bool>,
    snap: &mut LayoutSnapshot,
) {
    match node {
        LayoutNode::Leaf(id) => {
            snap.visible_panes.push((*id, rect));
            snap.all_rects.insert(*id, rect);
        }
        LayoutNode::Stack { panes, active_idx } => {
            for id in panes {
                snap.all_rects.insert(*id, rect);
            }
            if !panes.is_empty() {
                let idx = (*active_idx).min(panes.len() - 1);
                snap.visible_panes.push((panes[idx], rect));
                snap.stack_bars.push(StackBarInfo {
                    container_rect: rect,
                    panes: panes.clone(),
                    active_idx: idx,
                });
            }
        }
        LayoutNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let r = ratio.clamp(0.15, 0.85);
            snap.dividers.push(DividerInfo {
                path: path.clone(),
                axis: *axis,
                split_rect: rect,
                ratio: r,
            });
            let (r1, r2) = match axis {
                Axis::Vertical => (
                    NormalizedRect {
                        x: rect.x,
                        y: rect.y,
                        w: rect.w * r,
                        h: rect.h,
                    },
                    NormalizedRect {
                        x: rect.x + rect.w * r,
                        y: rect.y,
                        w: rect.w * (1.0 - r),
                        h: rect.h,
                    },
                ),
                Axis::Horizontal => (
                    NormalizedRect {
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h * r,
                    },
                    NormalizedRect {
                        x: rect.x,
                        y: rect.y + rect.h * r,
                        w: rect.w,
                        h: rect.h * (1.0 - r),
                    },
                ),
            };
            path.push(false);
            walk_rect(first, r1, path, snap);
            path.pop();
            path.push(true);
            walk_rect(second, r2, path, snap);
            path.pop();
        }
    }
}

fn split_pane(
    node: &mut LayoutNode,
    anchor: PaneId,
    new_id: PaneId,
    axis: Axis,
    new_second: bool,
) -> bool {
    match node {
        LayoutNode::Leaf(id) if *id == anchor => {
            let old = std::mem::replace(node, LayoutNode::Leaf(anchor));
            let new_leaf = LayoutNode::Leaf(new_id);
            *node = if new_second {
                LayoutNode::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(old),
                    second: Box::new(new_leaf),
                }
            } else {
                LayoutNode::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(new_leaf),
                    second: Box::new(old),
                }
            };
            true
        }
        LayoutNode::Stack { panes, .. } if panes.contains(&anchor) => {
            let old = std::mem::replace(node, LayoutNode::Leaf(anchor));
            let new_leaf = LayoutNode::Leaf(new_id);
            *node = if new_second {
                LayoutNode::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(old),
                    second: Box::new(new_leaf),
                }
            } else {
                LayoutNode::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(new_leaf),
                    second: Box::new(old),
                }
            };
            true
        }
        LayoutNode::Split { first, second, .. } => {
            split_pane(first, anchor, new_id, axis, new_second)
                || split_pane(second, anchor, new_id, axis, new_second)
        }
        _ => false,
    }
}

fn stack_pane_into(node: &mut LayoutNode, anchor: PaneId, new_id: PaneId) -> bool {
    match node {
        LayoutNode::Leaf(id) if *id == anchor => {
            *node = LayoutNode::Stack {
                panes: vec![anchor, new_id],
                active_idx: 1,
            };
            true
        }
        LayoutNode::Stack { panes, active_idx } if panes.contains(&anchor) => {
            if !panes.contains(&new_id) {
                panes.push(new_id);
                *active_idx = panes.len() - 1;
            }
            true
        }
        LayoutNode::Split { first, second, .. } => {
            stack_pane_into(first, anchor, new_id) || stack_pane_into(second, anchor, new_id)
        }
        _ => false,
    }
}

fn activate_in_stack(node: &mut LayoutNode, target: PaneId) -> bool {
    match node {
        LayoutNode::Leaf(id) => *id == target,
        LayoutNode::Stack { panes, active_idx } => {
            if let Some(pos) = panes.iter().position(|p| *p == target) {
                *active_idx = pos;
                true
            } else {
                false
            }
        }
        LayoutNode::Split { first, second, .. } => {
            activate_in_stack(first, target) || activate_in_stack(second, target)
        }
    }
}

fn remove_pane(node: &mut LayoutNode, target: PaneId) -> bool {
    match node {
        LayoutNode::Leaf(_) => false,
        LayoutNode::Stack { panes, active_idx } => {
            if let Some(pos) = panes.iter().position(|p| *p == target) {
                panes.remove(pos);
                if pos < *active_idx { *active_idx -= 1; }
                if panes.len() == 1 {
                    *node = LayoutNode::Leaf(panes[0]);
                } else if !panes.is_empty() {
                    *active_idx = (*active_idx).min(panes.len() - 1);
                }
                true
            } else {
                false
            }
        }
        LayoutNode::Split { first, second, .. } => {
            // 直接子节点如果是叶子且命中，提升另一半
            if matches!(first.as_ref(), LayoutNode::Leaf(id) if *id == target) {
                let dummy = LayoutNode::Leaf(PaneId(0));
                let surviving = std::mem::replace(second.as_mut(), dummy);
                *node = surviving;
                return true;
            }
            if matches!(second.as_ref(), LayoutNode::Leaf(id) if *id == target) {
                let dummy = LayoutNode::Leaf(PaneId(0));
                let surviving = std::mem::replace(first.as_mut(), dummy);
                *node = surviving;
                return true;
            }
            if remove_pane(first, target) {
                // 如果 stack 移空则不会发生（len==1 变 Leaf），直接返回 true
                return true;
            }
            remove_pane(second, target)
        }
    }
}

fn resize_pane(node: &mut LayoutNode, target: PaneId, axis: Axis, step: Step) -> bool {
    match node {
        LayoutNode::Leaf(_) | LayoutNode::Stack { .. } => false,
        LayoutNode::Split {
            axis: node_axis,
            ratio,
            first,
            second,
        } => {
            let in_first = node_contains(first, target);
            let in_second = node_contains(second, target);
            if !in_first && !in_second {
                return false;
            }
            // 优先让更深层的匹配 Split 调整（离 target 最近的祖先分割线）
            if resize_pane(first, target, axis, step) || resize_pane(second, target, axis, step) {
                return true;
            }
            if *node_axis != axis {
                return false;
            }
            let delta = 0.15_f32;
            *ratio = match step {
                Step::Equal => 0.5,
                Step::Larger => {
                    if in_first {
                        (*ratio + delta).clamp(0.15, 0.85)
                    } else {
                        (*ratio - delta).clamp(0.15, 0.85)
                    }
                }
                Step::Smaller => {
                    if in_first {
                        (*ratio - delta).clamp(0.15, 0.85)
                    } else {
                        (*ratio + delta).clamp(0.15, 0.85)
                    }
                }
            };
            true
        }
    }
}

fn swap_panes(node: &mut LayoutNode, a: PaneId, b: PaneId) {
    match node {
        LayoutNode::Leaf(id) => {
            if *id == a {
                *id = b;
            } else if *id == b {
                *id = a;
            }
        }
        LayoutNode::Stack { panes, .. } => {
            for p in panes.iter_mut() {
                if *p == a {
                    *p = b;
                } else if *p == b {
                    *p = a;
                }
            }
        }
        LayoutNode::Split { first, second, .. } => {
            swap_panes(first, a, b);
            swap_panes(second, a, b);
        }
    }
}

fn set_ratio_at_path(node: &mut LayoutNode, path: &[bool], ratio: f32) -> bool {
    match (node, path.first()) {
        (LayoutNode::Split { ratio: r, .. }, None) => {
            *r = ratio;
            true
        }
        (LayoutNode::Split { first, second, .. }, Some(go_second)) => {
            if *go_second {
                set_ratio_at_path(second, &path[1..], ratio)
            } else {
                set_ratio_at_path(first, &path[1..], ratio)
            }
        }
        _ => false,
    }
}

fn set_stack_idx(node: &mut LayoutNode, member: PaneId, idx: usize) -> Option<PaneId> {
    match node {
        LayoutNode::Stack { panes, active_idx } if panes.contains(&member) => {
            if panes.is_empty() {
                return None;
            }
            *active_idx = idx.min(panes.len() - 1);
            Some(panes[*active_idx])
        }
        LayoutNode::Split { first, second, .. } => {
            set_stack_idx(first, member, idx).or_else(|| set_stack_idx(second, member, idx))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_split_and_stack_lifecycle() {
        let mut tree = LayoutTree::new();
        assert_eq!(tree.pane_count(), 1);

        let p2 = tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        assert_eq!(p2, PaneId(2));
        assert_eq!(tree.focused, p2);

        let p3 = tree.apply_spawn(
            SpawnLayout::Stack,
            None,
            Some(Region::Right),
            None,
        );
        assert_eq!(p3, PaneId(3));
        let snap = tree.snapshot();
        assert_eq!(snap.stack_bars.len(), 1);
        assert_eq!(snap.stack_bars[0].panes, vec![PaneId(2), PaneId(3)]);
        assert_eq!(snap.visible_panes.len(), 2);
    }

    #[test]
    fn resize_width_and_height_in_nested_layout() {
        let mut tree = LayoutTree::new();
        tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        let id = tree.apply_spawn(SpawnLayout::Split, Some(Dir::Down), None, None);
        let before = tree.all_rects()[&id];
        tree.apply_ui(id, UiOp::Resize, None, None, Some(Dir::H), Some(Step::Larger))
            .unwrap();
        let wider = tree.all_rects()[&id];
        assert!(wider.w > before.w);
        assert_eq!(wider.h, before.h);
        tree.apply_ui(id, UiOp::Resize, None, None, Some(Dir::V), Some(Step::Smaller))
            .unwrap();
        let shorter = tree.all_rects()[&id];
        assert_eq!(shorter.w, wider.w);
        assert!(shorter.h < wider.h);
    }

    #[test]
    fn resize_adjusts_nearest_matching_split_and_clamps() {
        let mut tree = LayoutTree::new();
        let p2 = tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        tree.apply_ui(
            PaneId(1),
            UiOp::Resize,
            None,
            None,
            Some(Dir::H),
            Some(Step::Larger),
        )
        .unwrap();
        let rects = tree.all_rects();
        assert!(rects[&PaneId(1)].w > 0.6);
        assert!(rects[&p2].w < 0.4);

        // Resize p2 larger repeatedly -> clamps at 0.85 for second (first >= 0.15)
        for _ in 0..8 {
            tree.apply_ui(
                p2,
                UiOp::Resize,
                None,
                None,
                Some(Dir::V),
                Some(Step::Larger),
            )
            .unwrap();
        }
        let rects = tree.all_rects();
        assert!((rects[&PaneId(1)].w - 0.15).abs() < 1e-4);
        assert!((rects[&p2].w - 0.85).abs() < 1e-4);
    }

    #[test]
    fn dock_and_stack_and_swap_work() {
        let mut tree = LayoutTree::new();
        let p2 = tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        let p3 = tree.apply_spawn(SpawnLayout::Split, Some(Dir::Down), None, Some(p2));

        // Swap p1 and p3
        tree.apply_ui(PaneId(1), UiOp::Swap, Some(p3), None, None, None)
            .unwrap();
        let rects = tree.all_rects();
        assert!(rects[&p3].x < 0.1);
        assert!(rects[&PaneId(1)].x > 0.4 && rects[&PaneId(1)].y > 0.4);

        // Stack p1 into bottom_left (or p3)
        tree.apply_ui(PaneId(1), UiOp::Stack, Some(p2), None, None, None)
            .unwrap();
        let snap = tree.snapshot();
        assert_eq!(snap.stack_bars.len(), 1);
        assert!(snap.stack_bars[0].panes.contains(&PaneId(1)));
        assert!(snap.stack_bars[0].panes.contains(&p2));

        // Close p1 -> stack collapses back to Leaf(p2)
        tree.apply_ui(PaneId(1), UiOp::Close, None, None, None, None)
            .unwrap();
        let snap2 = tree.snapshot();
        assert!(snap2.stack_bars.is_empty());
        assert_eq!(tree.pane_count(), 2);
    }

    #[test]
    fn zoom_keeps_stack_metadata_but_only_shows_the_active_terminal() {
        let mut layout = LayoutTree::new();
        let second = layout.apply_spawn(SpawnLayout::Stack, None, None, None);
        layout.apply_ui(second, UiOp::Zoom, None, None, None, None).unwrap();
        for index in [0, 1, 0] {
            let id = layout.cycle_stack_tab(second, index).unwrap();
            let snap = layout.snapshot();
            assert_eq!(snap.stack_bars[0].panes, [PaneId(1), second]);
            assert_eq!(snap.stack_bars[0].active_idx, index);
            assert_eq!(snap.visible_panes.len(), 1);
            assert_eq!(snap.visible_panes[0].0, id);
            assert_eq!(layout.zoomed, Some(id));
        }
    }

    #[test]
    fn zoom_unzoom_and_cannot_close_last_pane() {
        let mut tree = LayoutTree::new();
        let p2 = tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        tree.apply_ui(p2, UiOp::Zoom, None, None, None, None)
            .unwrap();
        let snap = tree.snapshot();
        assert_eq!(snap.visible_panes.len(), 1);
        assert_eq!(snap.visible_panes[0].0, p2);
        assert_eq!(snap.visible_panes[0].1, NormalizedRect::full());

        tree.apply_ui(p2, UiOp::Unzoom, None, None, None, None)
            .unwrap();
        assert_eq!(tree.snapshot().visible_panes.len(), 2);

        tree.apply_ui(p2, UiOp::Close, None, None, None, None)
            .unwrap();
        assert!(tree
            .apply_ui(PaneId(1), UiOp::Close, None, None, None, None)
            .is_err());
    }

    #[test]
    fn close_and_hide_return_to_previous_without_unhiding_it() {
        for op in [UiOp::Close, UiOp::Hide] {
            let mut tree = LayoutTree::new();
            let previous = tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
            let current = tree.apply_spawn(SpawnLayout::Stack, None, None, Some(previous));
            tree.apply_ui(current, op, None, None, None, None).unwrap();
            assert_eq!(tree.focused, previous);
            assert!(tree.snapshot().visible_panes.iter().any(|(id, _)| *id == previous));
            assert_eq!(tree.previous_focus(), (op == UiOp::Hide).then_some(current));
            tree.apply_ui(previous, UiOp::Close, None, None, None, None).unwrap();
            assert_eq!(tree.focused, PaneId(1));
            assert_eq!(tree.hidden.contains(&current), op == UiOp::Hide);
        }
    }

    #[test]
    fn close_retraces_focus_across_stacks_and_skips_removed_ids() {
        let mut tree = LayoutTree::new();
        tree.set_min_tile(0.22, 0.23);
        for _ in 2..=7 {
            tree.apply_spawn(SpawnLayout::Split, None, None, None);
        }
        let snap = tree.snapshot();
        assert_eq!(snap.visible_panes.len(), 5);
        assert_eq!(snap.stack_bars[0].panes, [PaneId(5), PaneId(6), PaneId(7)]);
        let mut copy = tree.clone();
        for i in (2..=7).rev() {
            copy.apply_ui(PaneId(i), UiOp::Close, None, None, None, None).unwrap();
            assert_eq!(copy.focused, PaneId(i - 1));
        }
        for (i, op) in [(3, UiOp::Focus), (6, UiOp::Focus), (3, UiOp::Hide),
                        (7, UiOp::Close), (6, UiOp::Close)] {
            tree.apply_ui(PaneId(i), op, None, None, None, None).unwrap();
        }
        assert_eq!(tree.focused, PaneId(5));
        assert_eq!(tree.hidden, [PaneId(3)]);
    }

    #[test]
    fn unzoom_with_a_hidden_reference_does_not_steal_the_focused_tab() {
        let mut t = LayoutTree::new();
        t.set_min_tile(0.7, 0.7);
        let second = t.apply_spawn(SpawnLayout::Stack, None, None, None);
        t.apply_ui(second, UiOp::Hide, None, None, None, None).unwrap();
        t.apply_ui(PaneId(1), UiOp::Zoom, None, None, None, None).unwrap();
        t.apply_ui(second, UiOp::Unzoom, None, None, None, None).unwrap();
        assert_eq!(t.hidden, [second]);
        assert_eq!(t.snapshot().visible_panes[0].0, t.focused);
    }

    #[test]
    fn hiding_another_pane_keeps_zoom_and_focus() {
        let mut tree = LayoutTree::new();
        let current = tree.apply_spawn(SpawnLayout::Split, None, None, None);
        tree.apply_ui(current, UiOp::Zoom, None, None, None, None).unwrap();
        tree.apply_ui(PaneId(1), UiOp::Hide, None, None, None, None).unwrap();
        assert_eq!(tree.focused, current);
        assert_eq!(tree.zoomed, Some(current));
    }

    #[test]
    fn directional_focus_navigation() {
        let mut tree = LayoutTree::new();
        let p2 = tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
        assert_eq!(tree.focused, p2);
        assert_eq!(tree.focus_direction(Dir::Left), Some(PaneId(1)));
        assert_eq!(tree.focus_direction(Dir::Right), Some(p2));
    }

    #[test]
    fn spawn_current_keeps_layout_zoom_and_switches_stack_tab() {
        let mut tree = LayoutTree::new();
        let p2 = tree.apply_spawn(SpawnLayout::Stack, None, None, Some(PaneId(1)));
        assert_eq!(tree.pane_count(), 2);
        assert_eq!(tree.focused, p2);

        // 在 zoomed 状态下原地切回 Stack 里的 p1
        tree.apply_ui(p2, UiOp::Zoom, None, None, None, None).unwrap();
        let spawned = tree.apply_spawn(SpawnLayout::Current, None, None, Some(PaneId(1)));
        assert_eq!(spawned, PaneId(1));
        assert_eq!(tree.pane_count(), 2);
        assert_eq!(tree.focused, PaneId(1));
        assert_eq!(tree.zoomed, Some(PaneId(1)));

        // Unzoom 后，Stack 已自动切到 p1 页
        tree.apply_ui(PaneId(1), UiOp::Unzoom, None, None, None, None).unwrap();
        let snap = tree.snapshot();
        assert_eq!(snap.stack_bars[0].active_idx, 0);
        assert_eq!(snap.visible_panes[0].0, PaneId(1));
    }
}
