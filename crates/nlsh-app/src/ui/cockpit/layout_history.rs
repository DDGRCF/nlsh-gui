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
    atlas: &mut GlyphAtlas,
    layout: &LayoutTree,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    right: &mut f32,
) {
    if *right < 480. {
        return;
    }
    for (redo, label) in [(true, "重做"), (false, "撤销")] {
        *right -= 42.;
        let rect = [*right, (TOP_BAR_H - 24.) * 0.5, 42., 24.];
        let enabled = ui.inline_banner.is_none() && layout.has_layout_history(redo);
        let hover = enabled && point_in_rect(ui.hover_pos, rect);
        if hover {
            layer.push_rounded_rect(
                rect[0],
                rect[1],
                42.,
                24.,
                6.,
                rgba_hex(BG_HOVER, 1.),
                0.,
                [0.; 4],
            );
        }
        layer.push_text(
            atlas,
            label,
            *right + 9.,
            text_y_centered(rect[1], 24., 11.5),
            11.5,
            if hover { TEXT_PRIMARY } else { TEXT_MUTED },
            if enabled { 1. } else { 0.4 },
            false,
            false,
            None,
        );
        if enabled {
            hits.push(HitRegion {
                rect,
                target: HitTarget::LayoutHistory { redo },
            });
        }
    }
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
            Tip::Lock if ui.locked_panes.contains(&layout.focused) => "解锁快捷键    Alt+M".into(),
            Tip::Lock => "锁定快捷键    Alt+M".into(),
            Tip::New => "新建面板    Alt+A".into(),
            Tip::Settings => "设置    Ctrl+,".into(),
            Tip::Notices if ui.notices.count() > 0 => {
                format!("{} 条未读通知    Alt+N", ui.notices.count())
            }
            Tip::Notices if ui.notices.muted => "通知 · 免打扰    Alt+N".into(),
            Tip::Notices => "通知    Alt+N".into(),
            Tip::History(_) => unreachable!(),
        };
        let w = atlas.measure_text_width(&text, 11.5, false) + 22.;
        let x = (hit.rect[0] + 14. - w / 2.).clamp(6., (ui.width - w - 6.).max(6.));
        let y = TOP_BAR_H + 4.;
        let layer = draw.add_layer(None);
        layer.push_rounded_rect(
            x,
            y,
            w,
            28.,
            6.,
            rgba_hex(BG_L2, 1.),
            1.,
            rgba_hex(BORDER_STRONG, 1.),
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
        format!("重做{label}    Alt+Shift+U")
    } else {
        format!("撤销{label}    Alt+U")
    };
    let layer = draw.add_layer(None);
    let x = hit.rect[0] + 21. - 112.;
    let y = TOP_BAR_H + 4.;
    layer.push_shadow(x, y, 224., 150., 10., 12., rgba_hex(0, 0.3));
    layer.push_rounded_rect(
        x,
        y,
        224.,
        150.,
        10.,
        rgba_hex(BG_L2, 1.),
        1.,
        rgba_hex(BORDER_STRONG, 1.),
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
