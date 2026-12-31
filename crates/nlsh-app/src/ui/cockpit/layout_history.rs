//! Read-only preview. The miniature uses the same live-ID projection as undo.
use super::*;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub(crate) struct Hover {
    pending: Option<(Tip, Instant)>,
    ready: Option<Tip>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tip {
    History(bool),
    Lock,
    Notices,
    New,
    Settings,
}
impl Tip {
    pub fn of(target: &HitTarget) -> Option<Self> {
        Some(match target {
            HitTarget::LayoutHistory { redo } => Self::History(*redo),
            HitTarget::ShortcutLock => Self::Lock,
            HitTarget::NoticeToggle => Self::Notices,
            HitTarget::AgentMenuBtn => Self::New,
            HitTarget::Settings => Self::Settings,
            _ => return None,
        })
    }
}
impl Hover {
    pub fn tick(&mut self, hovered: Option<Tip>, now: Instant) -> (bool, Option<Instant>) {
        let previous = self.ready;
        if self.pending.map(|(redo, _)| redo) != hovered {
            self.pending = hovered.map(|redo| (redo, now + Duration::from_millis(320)));
        }
        self.ready = self
            .pending
            .filter(|&(_, at)| at <= now)
            .map(|(redo, _)| redo);
        (
            self.ready != previous,
            self.pending.map(|(_, at)| at).filter(|&at| at > now),
        )
    }
}

pub(super) fn buttons(
    layer: &mut DrawLayer,
    _atlas: &mut GlyphAtlas,
    layout: &LayoutTree,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    right: &mut f32,
) {
    if *right < 420. {
        return;
    }
    let btn_y = (TOP_BAR_H - 24.) * 0.5;
    for (redo, _) in [(true, "重做"), (false, "撤销")] {
        *right -= 28.;
        let rect = [*right, btn_y, 26., 24.];
        let enabled = ui.inline_banner.is_none() && layout.has_layout_history(redo);
        let hover = enabled && point_in_rect(ui.hover_pos, rect);
        if hover {
            layer.push_rounded_rect(
                rect[0],
                rect[1],
                rect[2],
                rect[3],
                6.,
                rgba_hex(BG_HOVER, 1.),
                0.,
                [0.; 4],
            );
        }
        let ink = rgba_hex(
            if hover { TEXT_PRIMARY } else { TEXT_SECONDARY },
            if enabled { 0.96 } else { 0.32 },
        );
        let cx = rect[0] + rect[2] * 0.5;
        let cy = TOP_BAR_H * 0.5;
        let dir = if redo { 1.0 } else { -1.0 };
        // 绘制简洁统一的矢量撤销/重做弯箭头，与右侧图标保持同一线宽。
        let shaft_x = if redo { cx - 4.0 } else { cx - 5.0 };
        layer.push_rect(shaft_x, cy - 3.5, 9.0, 1.35, ink);
        let hook_x = if redo { cx - 5.0 } else { cx + 3.65 };
        layer.push_rect(hook_x, cy - 3.5, 1.35, 6.2, ink);
        layer.push_rect(
            if redo { cx - 5.0 } else { cx - 1.0 },
            cy + 2.0,
            6.0,
            1.35,
            ink,
        );
        let tip_x = cx + dir * 5.0;
        let tip_y = cy - 2.85;
        for step in 0..4 {
            let d = step as f32 * 0.95;
            layer.push_rect(tip_x - dir * d - 0.6, tip_y - d - 0.6, 1.25, 1.25, ink);
            layer.push_rect(tip_x - dir * d - 0.6, tip_y + d - 0.6, 1.25, 1.25, ink);
        }
        if enabled {
            hits.push(HitRegion {
                rect,
                target: HitTarget::LayoutHistory { redo },
            });
        }
    }
    *right -= 6.;
    layer.push_rect(
        *right + 2.,
        9.,
        1.,
        TOP_BAR_H - 18.,
        rgba_hex(BORDER_SUBTLE, 0.75),
    );
    *right -= 4.;
}

pub(super) fn render(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    layout: &LayoutTree,
    ui: &UiState,
    hits: &[HitRegion],
) {
    let Some(tip) = ui.history_hover.ready else {
        return;
    };
    let Tip::History(redo) = tip else {
        let Some(hit) = hits
            .iter()
            .find(|h| Tip::of(&h.target) == Some(tip) && point_in_rect(ui.hover_pos, h.rect))
        else {
            return;
        };
        let text = match tip {
            Tip::Lock if ui.locked_panes.contains(&layout.focused) => crate::ui::i18n::t("解锁快捷键    Alt+M", "Unlock keys    Alt+M").into(),
            Tip::Lock => crate::ui::i18n::t("锁定快捷键    Alt+M", "Lock keys    Alt+M").into(),
            Tip::New => crate::ui::i18n::t("新建面板    Alt+A", "New pane    Alt+A").into(),
            Tip::Settings => crate::ui::i18n::t("设置    Ctrl+,", "Settings    Ctrl+,").into(),
            Tip::Notices => {
                let sum = ui.notices.global_summary();
                let en = crate::ui::i18n::is_en();
                let mut parts: Vec<String> = Vec::new();
                if sum.approvals > 0 {
                    parts.push(if en { format!("{} approval", sum.approvals) } else { format!("待审批 {}", sum.approvals) });
                }
                if sum.questions > 0 {
                    parts.push(if en { format!("{} answer", sum.questions) } else { format!("待回答 {}", sum.questions) });
                }
                if sum.errors > 0 {
                    parts.push(if en { format!("{} error", sum.errors) } else { format!("报错 {}", sum.errors) });
                }
                let unread = sum.unread.max(if sum.action_total() == 0 { ui.notices.count() } else { 0 });
                if unread > 0 {
                    parts.push(if en { format!("{unread} unread") } else { format!("未读 {unread}") });
                }
                if !parts.is_empty() {
                    let prefix = if en { "Board" } else { "看板" };
                    format!("{prefix} · {}    Alt+N", parts.join(" · "))
                } else if ui.notices.muted {
                    crate::ui::i18n::t("任务看板 · 免打扰    Alt+N", "Task Board · Muted    Alt+N").into()
                } else {
                    crate::ui::i18n::t("任务看板    Alt+N", "Task Board    Alt+N").into()
                }
            }
            Tip::History(_) => unreachable!(),
        };
        let w = atlas.measure_text_width(&text, 11.5, false) + 22.;
        let x = (hit.rect[0] + hit.rect[2] * 0.5 - w / 2.).clamp(6., (ui.width - w - 6.).max(6.));
        let y = TOP_BAR_H + 4.;
        let layer = draw.add_layer(None);
        layer.push_drop_shadow(x, y, w, 28., 7., 12., 5., rgba_hex(0, 0.45));
        layer.push_gradient_rect(
            x,
            y,
            w,
            28.,
            7.,
            rgba_hex(BG_L3, 0.98),
            rgba_hex(BG_L2, 0.98),
            1.,
            rgba_hex(BORDER_STRONG, 0.9),
            0.07,
        );
        layer.push_text(
            atlas,
            &text,
            x + 11.,
            text_y_centered(y, 28., 11.5),
            11.5,
            TEXT_PRIMARY,
            1.,
            false,
            false,
            None,
        );
        return;
    };
    let Some(hit) = hits.iter().find(|h| {
        matches!(h.target, HitTarget::LayoutHistory { redo: r } if r == redo)
            && point_in_rect(ui.hover_pos, h.rect)
    }) else {
        return;
    };
    let mut target = layout.clone();
    let action = if redo {
        target.redo_layout()
    } else {
        target.undo_layout()
    };
    let Some(label) = action else { return };
    let title = if redo {
        if crate::ui::i18n::is_en() {
            format!("Redo {}    Alt+Shift+U", crate::ui::i18n::tr(label))
        } else {
            format!("重做{label}    Alt+Shift+U")
        }
    } else if crate::ui::i18n::is_en() {
        format!("Undo {}    Alt+U", crate::ui::i18n::tr(label))
    } else {
        format!("撤销{label}    Alt+U")
    };
    let layer = draw.add_layer(None);
    let x = hit.rect[0] + hit.rect[2] * 0.5 - 112.;
    let y = TOP_BAR_H + 4.;
    layer.push_drop_shadow(x, y, 224., 150., 10., 18., 8., rgba_hex(0, 0.48));
    layer.push_gradient_rect(
        x,
        y,
        224.,
        150.,
        10.,
        rgba_hex(BG_L3, 0.98),
        rgba_hex(BG_L2, 0.98),
        1.,
        rgba_hex(BORDER_STRONG, 0.95),
        0.08,
    );
    layer.push_text(
        atlas,
        &title,
        x + 12.,
        y + 10.,
        11.5,
        TEXT_SECONDARY,
        1.,
        false,
        false,
        Some(200.),
    );
    for (id, tile) in target.snapshot().visible_panes {
        let left = x + 12. + tile.x * 204.;
        let top = y + 34. + tile.y * 108.;
        let w = tile.w * 204. - 4.;
        let h = tile.h * 108. - 4.;
        if w < 2. || h < 2. {
            continue;
        }
        let color = if id == target.focused {
            ACCENT_PRIMARY
        } else {
            TEXT_MUTED
        };
        layer.push_rounded_rect(
            left,
            top,
            w,
            h,
            4.,
            rgba_hex(color, 0.12),
            1.,
            rgba_hex(color, 0.55),
        );
        let n = id.0.to_string();
        let tw = atlas.measure_text_width(&n, 11., false);
        if w >= tw + 4. && h >= 15. {
            layer.push_text(
                atlas,
                &n,
                left + (w - tw) * 0.5,
                text_y_centered(top, h, 11.),
                11.,
                color,
                1.,
                false,
                false,
                None,
            );
        }
    }
}
