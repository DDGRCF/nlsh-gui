//! 选择器按稳定编号排列，包括隐藏在堆叠中的面板。
use super::cockpit::{
    friendly_agent_name, pane_badge, point_in_rect, text_y_centered, HitRegion, HitTarget, UiState,
};
use crate::render::{theme::*, DrawList, GlyphAtlas};
use nlsh_core::PaneId;
use nlsh_layout::PaneRegistry;

// Store only the project IDs for this invocation. Moving the cursor must not
// clone terminal history, directory listings, or other PaneRecord fields.
#[derive(Debug, Clone)]
pub struct Picker {
    ids: Vec<PaneId>,
    cursor: PaneId,
    digits: String,
    agent: Option<nlsh_core::AgentKind>,
    confirm_number: bool,
}

impl Picker {
    pub(super) fn index(&self) -> usize {
        let selected=self.selected().unwrap_or(self.cursor);
        self.ids.iter().position(|id|*id==selected).unwrap_or_default()
    }
    pub(super) fn new(layout: &nlsh_layout::LayoutTree, initial: PaneId) -> Self {
        let mut ids = layout.all_panes();
        ids.sort_unstable();
        let cursor = if ids.contains(&initial) {
            initial
        } else {
            layout.focused
        };
        let confirm_number = ids.last().is_some_and(|id| id.0 >= 10);
        Self {
            ids,
            cursor,
            digits: String::new(),
            agent: None,
            confirm_number,
        }
    }

    pub(super) fn narrow(&mut self, text: &str, registry: &PaneRegistry) {
        if text.contains(['「', '“', '"']) || text.contains("标题") {
            return;
        }
        let names = super::panel_plan::named(&text.to_ascii_lowercase());
        let [agent] = names.as_slice() else { return };
        let hits: Vec<_> = self
            .ids
            .iter()
            .copied()
            .filter(|id| {
                registry.get(*id).is_some_and(|rec| {
                    rec.agent == *agent
                        && !matches!(rec.activity, nlsh_core::AgentActivity::Exited(_))
                })
            })
            .collect();
        if hits.len() >= 2 {
            self.agent = Some(*agent);
            if !hits.contains(&self.cursor) {
                self.cursor = hits[0];
            }
            self.ids = hits;
        }
    }

    pub(super) fn contains(&self, id: PaneId) -> bool {
        self.ids.contains(&id)
    }

    // If the selected PTY exits, keep the overlay open until the user
    // explicitly moves again. Enter must never reach a different terminal.
    pub(super) fn remove(&mut self, id: PaneId) -> bool {
        self.ids.retain(|candidate| *candidate != id);
        self.ids.is_empty()
    }

    pub(super) fn selected(&self) -> Option<PaneId> {
        if self.digits.is_empty() {
            return self.contains(self.cursor).then_some(self.cursor);
        }
        if self.digits.starts_with('0') {
            return None;
        }
        let id = PaneId(self.digits.parse().ok()?);
        self.contains(id).then_some(id)
    }

    pub(super) fn step(&mut self, delta: i32) {
        let from = self.selected().unwrap_or(self.cursor);
        self.digits.clear();
        if let Some(i) = self.ids.iter().position(|id| *id == from) {
            self.cursor = self.ids[(i as i32 + delta).rem_euclid(self.ids.len() as i32) as usize];
        } else if !self.ids.is_empty() {
            let next = self.ids.partition_point(|id| *id < from);
            let index = if delta < 0 {
                next + self.ids.len() - 1
            } else {
                next
            };
            self.cursor = self.ids[index % self.ids.len()];
        }
    }

    pub(super) fn digit(&mut self, ch: char) -> Option<PaneId> {
        if !ch.is_ascii_digit() || self.digits.len() > 10 {
            return None;
        }
        if !self.confirm_number {
            let id = PaneId(ch as u32 - '0' as u32);
            if self.contains(id) {
                return Some(id);
            }
            self.digits.clear();
        }
        self.digits.push(ch);
        None
    }

    pub(super) fn backspace(&mut self) {
        self.digits.pop();
    }
}

pub(super) fn render(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    registry: &PaneRegistry,
    ui: &UiState,
    layout: &nlsh_layout::LayoutTree,
    picker: &Picker,
    hits: &mut Vec<HitRegion>,
) {
    let rects = layout.all_rects();
    let rows: Vec<_> = picker
        .ids
        .iter()
        .filter_map(|id| registry.get(*id))
        .collect();
    let selected = picker.selected();
    let idx = rows
        .iter()
        .position(|r| r.id == selected.unwrap_or(picker.cursor))
        .unwrap_or(0);
    let width = (ui.width - 32.0).clamp(240.0, 480.0);
    let visible = rows
        .len()
        .min(((ui.height - 116.0) / 40.0).clamp(1.0, 10.0) as usize);
    let start = idx.saturating_sub(visible / 2).min(rows.len() - visible);
    let height = if selected.is_none(){84.}else{56.} + visible as f32 * 40.0 + super::menu::FOOTER;
    let x = ((ui.width - width) * 0.5).round();
    let y = ((ui.height - height) * 0.4 + ui.menu_motion.rise).round();
    let layer = draw.add_layer(None);
    layer.push_rect(0.0, 0.0, ui.width, ui.height, rgba_hex(0x000000, 0.48));
    layer.push_drop_shadow(x, y, width, height, 12.0, 28.0, 12.0, rgba_hex(0x000000, 0.58));
    layer.push_gradient_rect(
        x,
        y,
        width,
        height,
        12.0,
        rgba_hex(BG_L2, 1.0),
        rgba_hex(BG_L1_FOCUSED, 1.0),
        1.0,
        rgba_hex(BORDER_STRONG, 0.95),
        0.08,
    );
    let title = match picker.agent {
        Some(agent) if super::i18n::is_en() => format!("Select {} pane", friendly_agent_name(agent)),
        Some(agent) => format!("选择 {} 面板", friendly_agent_name(agent)),
        None => super::i18n::t("切换面板", "Switch Pane").to_owned(),
    };
    let counter = if rows.len()==1 && picker.digits.is_empty(){String::new()} else if selected.is_none() && picker.digits.is_empty() {
        format!("— / {}", rows.len())
    } else if picker.digits.is_empty() {
        format!("{} / {}", idx + 1, rows.len())
    } else {
        format!("p{}", picker.digits)
    };
    let tw = atlas.measure_text_width(&counter, 11.5, false);
    layer.push_text(
        atlas,
        &title,
        x + 18.0,
        y + 13.0,
        14.0,
        TEXT_PRIMARY,
        1.0,
        false,
        true,
        Some(width - tw - 48.0),
    );
    if !counter.is_empty() {
        let cap_w = tw + 12.0;
        let cap_x = x + width - 16.0 - cap_w;
        layer.push_rounded_rect(
            cap_x,
            y + 12.0,
            cap_w,
            19.0,
            5.0,
            rgba_hex(BG_L3, 0.8),
            0.75,
            rgba_hex(BORDER_SUBTLE, 0.9),
        );
        layer.push_text(
            atlas,
            &counter,
            cap_x + 6.0,
            text_y_centered(y + 12.0, 19.0, 11.0),
            11.0,
            TEXT_SECONDARY,
            1.0,
            false,
            false,
            None,
        );
    }
    layer.push_rect(x + 14.0, y + 39.0, width - 28.0, 1.0, rgba_hex(BORDER_SUBTLE, 0.72));
    for (i, rec) in rows.iter().skip(start).take(visible).enumerate() {
        let top = y + 44.0 + i as f32 * 40.0;
        let rect = [x + 8.0, top, width - 16.0, 38.0];
        let active = selected == Some(rec.id);
        if active || point_in_rect(ui.hover_pos, rect) {
            let row_y = top + if active { ui.menu_motion.offset(idx, i, visible, 40.) } else { 0. };
            layer.push_gradient_rect(
                rect[0],
                row_y,
                rect[2],
                rect[3],
                7.0,
                if active { rgba_hex(ACCENT_PRIMARY, 0.2) } else { rgba_hex(BG_HOVER, 0.72) },
                if active { rgba_hex(ACCENT_PRIMARY, 0.11) } else { rgba_hex(BG_HOVER, 0.55) },
                if active { 1.0 } else { 0.0 },
                if active { rgba_hex(ACCENT_PRIMARY, 0.35) } else { [0.0; 4] },
                if active { 0.05 } else { 0.0 },
            );
            if active {
                layer.push_rounded_rect(rect[0] + 1.0, row_y + 8.0, 2.5, rect[3] - 16.0, 1.25, rgba_hex(ACCENT_PRIMARY, 0.95), 0.0, [0.0; 4]);
            }
        }
        let bw = pane_badge(
            layer,
            atlas,
            rec.id,
            [x + 18.0, top + 19.0],
            focus_edge_color(rec.agent),
            active,
            1.0,
        );
        let tx = x + 28.0 + bw.max(25.0);
        let name_x = if !ui.ascii_icons {
            let ag_tint = focus_edge_color(rec.agent);
            layer.push_rounded_rect(
                tx,
                top + 8.0,
                22.0,
                22.0,
                5.5,
                rgba_hex(ag_tint, if active { 0.19 } else { 0.1 }),
                0.5,
                rgba_hex(ag_tint, if active { 0.3 } else { 0.18 }),
            );
            if super::cockpit::draw_agent_mark(layer, atlas, rec.agent, false, [tx + 4.0, top + 19.0], 14., 1.) {
                tx + 29.
            } else {
                tx + 29.
            }
        } else {
            tx
        };
        let label=friendly_agent_name(rec.agent);
        let tx=name_x+layer.push_text(atlas,label,name_x,text_y_centered(top,38.,12.),
            12.,TEXT_PRIMARY,1.,false,true,Some((width-174.).clamp(42.,100.)))+10.;
        // 即使已放大单个面板，也显示它在完整布局中的相对位置。
        let right = x + width - 18.0;
        if let Some(rect) = rects.get(&rec.id).filter(|_|rows.len()>1 && !layout.floating.active(rec.id)) {
            let mx = right - 24.0;
            let my = top + 11.0;
            layer.push_rounded_rect(
                mx,
                my,
                24.0,
                16.0,
                3.0,
                rgba_hex(BG_L0, 0.7),
                1.0,
                rgba_hex(TEXT_MUTED, 0.65),
            );
            let rw = (20.0 * rect.w).max(2.0);
            let rh = (12.0 * rect.h).max(2.0);
            layer.push_rect(
                mx + 2.0 + (20.0 * rect.x).min(20.0 - rw),
                my + 2.0 + (12.0 * rect.y).min(12.0 - rh),
                rw,
                rh,
                rgba_hex(
                    if active {
                        ACCENT_PRIMARY
                    } else {
                        TEXT_SECONDARY
                    },
                    1.0,
                ),
            );
        }
        if layout.hidden.contains(&rec.id) || layout.floating.active(rec.id) {
            layer.push_text(
                atlas,
                if layout.hidden.contains(&rec.id)||layout.floating.concealed {
                    super::i18n::t("已隐藏", "Hidden")
                } else {
                    super::i18n::t("悬浮", "Float")
                },
                right - 37.,
                text_y_centered(top, 38., 11.),
                11.,
                TEXT_MUTED,
                1.,
                false,
                false,
                None,
            );
        }
        let right = right - if rows.len()>1 {36.0}else{0.};
        if rows.len()>1 && rec.id == layout.focused {
            layer.push_text(
                atlas,
                super::i18n::t("当前", "Active"),
                right - 24.0,
                text_y_centered(top, 38.0, 11.0),
                11.0,
                TEXT_SECONDARY,
                1.0,
                false,
                false,
                None,
            );
        }
        let right = right - if rows.len()>1 {36.0}else{0.};
        if right > tx + 14.0 {
            layer.push_text(
                atlas,
                super::cockpit::session_title(rec).unwrap_or_else(|| std::path::Path::new(&rec.cwd).file_name().and_then(|s|s.to_str()).unwrap_or(&rec.cwd)),
                tx,
                text_y_centered(top, 38.0, 12.0),
                12.0,
                TEXT_SECONDARY,
                1.0,
                false,
                false,
                Some(right - tx),
            );
        }
        hits.push(HitRegion {
            rect,
            target: HitTarget::PickerRow(rec.id),
        });
    }
    super::menu::footer(layer, atlas, ui, hits, [x, y + height, width]);
    if selected.is_some(){return;}
    layer.push_text(
        atlas,
        if picker.digits.is_empty() {
            super::i18n::t("面板已关闭，请重新选择", "Pane closed, select another")
        } else {
            super::i18n::t("请输入完整面板编号", "Enter full pane number")
        },
        x + 18.0,
        y + height - super::menu::FOOTER - 27.0,
        11.0,
        TEXT_SECONDARY,
        1.0,
        false,
        false,
        Some(width - 36.0),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use nlsh_layout::{LayoutTree, PaneRecord};
    #[test]
    fn cycles_by_id_across_gaps() {
        let layout = LayoutTree::group(&[PaneId(1), PaneId(12), PaneId(4)]).unwrap();
        let mut picker = Picker::new(&layout, PaneId(1));
        picker.step(-1);
        assert_eq!(picker.selected(), Some(PaneId(12)));
        picker.step(1);
        assert_eq!(picker.selected(), Some(PaneId(1)));
        assert!(!picker.remove(PaneId(4)));
        picker.step(1);
        assert_eq!(picker.selected(), Some(PaneId(12)));
        assert!(!picker.remove(PaneId(12)));
        assert_eq!(picker.selected(), None);
        picker.step(1);
        assert_eq!(picker.selected(), Some(PaneId(1)));
        assert!(picker.remove(PaneId(1)));
    }

    #[test]
    fn numeric_selection_does_not_commit_a_prefix_or_reuse_an_invalid_id() {
        let layout = LayoutTree::group(&[PaneId(1), PaneId(12), PaneId(107)]).unwrap();
        let mut picker = Picker::new(&layout, PaneId(107));
        assert_eq!(picker.digit('1'), None);
        assert_eq!(picker.selected(), Some(PaneId(1)));
        assert_eq!(picker.digit('9'), None);
        assert_eq!(picker.selected(), None);
        picker.backspace();
        assert_eq!(picker.digit('2'), None);
        assert_eq!(picker.selected(), Some(PaneId(12)));
        picker.step(1);
        assert_eq!(picker.selected(), Some(PaneId(107)));
        for ch in "107".chars() {
            assert_eq!(picker.digit(ch), None);
        }
        assert_eq!(picker.selected(), Some(PaneId(107)));
    }

    #[test]
    fn ambiguous_agent_uses_only_live_candidates_in_this_project() {
        use nlsh_core::{AgentActivity, AgentKind};
        let layout = LayoutTree::group(&[PaneId(1), PaneId(4), PaneId(6), PaneId(8)]).unwrap();
        let mut registry = PaneRegistry::new();
        for n in [1, 4, 6, 8, 10] {
            let mut r = PaneRecord::new(PaneId(n), ".".into());
            if n != 1 {
                r.agent = AgentKind::Pi;
            }
            if n == 6 {
                r.activity = AgentActivity::Exited(0);
            }
            registry.insert(r);
        }
        let mut picker = Picker::new(&layout, PaneId(1));
        picker.narrow("打开 Pi 那一格", &registry);
        assert_eq!(picker.ids, [PaneId(4), PaneId(8)]);
        assert_eq!(picker.selected(), Some(PaneId(4)));
        assert_eq!(picker.digit('1'), None);
        picker.step(-1);
        assert_eq!(picker.selected(), Some(PaneId(8)));
    }
}
