use super::cockpit::{text_y_centered, UiState};
use crate::render::{theme::*, DrawLayer, GlyphAtlas};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub(crate) struct ResultHint {
    label: &'static str,
    tint: u32,
    pub until: Instant,
}
impl ResultHint {
    pub fn new(code: &str) -> Option<Self> {
        let (label, tint) = match code {
            "applied" => ("已完成", STATUS_GREEN),
            "ignored" => ("已忽略", STATUS_ORANGE),
            "stale" | "cancelled" => ("已取消", STATUS_ORANGE),
            "clarify" => ("待选择", STATUS_ORANGE),
            "rejected" => ("未执行", STATUS_ORANGE),
            "partial" => ("部分完成", STATUS_ORANGE),
            "unavailable" | "failed" => ("执行失败", STATUS_RED),
            _ => return None,
        };
        Some(Self {
            label,
            tint,
            until: Instant::now()
                + Duration::from_millis(if tint == STATUS_GREEN { 1400 } else { 3000 }),
        })
    }
}

pub fn draw(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    right: f32,
    cy: f32,
) -> f32 {
    let (text, color, alpha) = if ui.inferring {
        (crate::ui::i18n::t("处理中", "Working"), ACCENT_PRIMARY, 1.)
    } else if let Some(result) = &ui.dock_result {
        let left = result
            .until
            .saturating_duration_since(Instant::now())
            .as_secs_f32();
        if left <= 0. {
            return 0.;
        }
        (
            crate::ui::i18n::tr(result.label),
            result.tint,
            if ui.motion.enabled {
                (left / 0.2).min(1.)
            } else {
                1.
            },
        )
    } else {
        return 0.;
    };
    let w = atlas.measure_text_width(text, 11.5, false);
    let cx = right - w - 13.;
    if ui.inferring {
        let phase = if ui.motion.enabled {
            ui.anim_phase * 7.
        } else {
            0.
        };
        for n in 0..8 {
            let angle = phase + n as f32 * std::f32::consts::FRAC_PI_4;
            layer.push_rounded_rect(
                cx + angle.cos() * 5. - 1.,
                cy + angle.sin() * 5. - 1.,
                2.,
                2.,
                1.,
                rgba_hex(color, 0.15 + n as f32 * 0.12),
                0.,
                [0.; 4],
            );
        }
    } else if color == STATUS_GREEN {
        layer.push_rounded_rect(
            cx - 3.,
            cy - 3.,
            6.,
            6.,
            3.,
            rgba_hex(color, alpha),
            0.,
            [0.; 4],
        );
    } else {
        layer.push_rounded_rect(
            cx - 6.,
            cy - 6.,
            12.,
            12.,
            6.,
            [0.; 4],
            1.,
            rgba_hex(color, alpha),
        );
        layer.push_rect(cx - 0.7, cy - 3.5, 1.4, 4., rgba_hex(color, alpha));
        layer.push_rect(cx - 0.7, cy + 2., 1.4, 1.4, rgba_hex(color, alpha));
    }
    layer.push_text(
        atlas,
        text,
        right - w,
        text_y_centered(cy - 10., 20., 11.5),
        11.5,
        color,
        alpha,
        false,
        false,
        None,
    );
    w + 30.
}

// Returns the width reserved to the right of the editable text.
pub(super) fn tail(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<super::cockpit::HitRegion>,
    right: f32,
    cy: f32,
    budget: f32,
) -> f32 {
    use super::cockpit::{point_in_rect, HitRegion, HitTarget as Hit, InlineBanner as Banner};
    let mut x = right;
    let left = right - budget + 10.;
    let Some(banner) = &ui.inline_banner else {
        let used = if budget >= 72. {
            draw(layer, atlas, ui, right, cy)
        } else {
            0.
        };
        if ui.queued_inputs == 0 {
            return used;
        }
        let queue = if crate::ui::i18n::is_en() {
            format!("Queued {}", ui.queued_inputs)
        } else {
            format!("排队 {}", ui.queued_inputs)
        };
        let w = atlas.measure_text_width(&queue, 11., false);
        if used + w + 12. > budget {
            return used;
        }
        layer.push_text(
            atlas,
            &queue,
            right - used - w,
            text_y_centered(cy - 10., 20., 11.),
            11.,
            TEXT_MUTED,
            1.,
            false,
            false,
            None,
        );
        return used + w + 12.;
    };
    let compact = budget < 365.;
    let mut actions = Vec::new();
    let (text, color) = match banner {
        Banner::Blocked { .. } => (crate::ui::i18n::t("已拦截", "Blocked").to_owned(), STATUS_RED),
        Banner::PendingFix { candidates, .. } => {
            for (i, c) in candidates.iter().take(3).enumerate() {
                actions.push((format!("{} {}", i + 1, c), Hit::FixCandidate(i)));
            }
            (crate::ui::i18n::t("待修正", "Fix").to_owned(), STATUS_ORANGE)
        }
        Banner::PendingConfirm { pane, cmd, risk } => {
            actions.push((crate::ui::i18n::t("Enter 确认", "Enter Confirm").into(), Hit::BannerConfirm));
            (format!("{pane} · {risk} · {cmd}"), STATUS_AMBER)
        }
        Banner::BusyPaneWarning {
            pane, running_proc, ..
        } => {
            actions.push((crate::ui::i18n::t("Enter 新开", "Enter Split").into(), Hit::BannerConfirm));
            actions.push((crate::ui::i18n::t("Ctrl+↵ 强发", "Ctrl+↵ Send").into(), Hit::BannerSecondary));
            let lbl = if crate::ui::i18n::is_en() {
                format!("{pane} · {running_proc} busy")
            } else {
                format!("{pane} · {running_proc} 忙碌")
            };
            (lbl, STATUS_ORANGE)
        }
        Banner::ManualClose {
            pane,
            reason,
            ends_session,
        } => {
            actions.push((crate::ui::i18n::t("Enter 关闭", "Enter Close").into(), Hit::BannerConfirm));
            let label = match (compact, *ends_session) {
                (true, true) => {
                    if crate::ui::i18n::is_en() { format!("Close {pane} & end session?") }
                    else { format!("关闭 {pane} 并结束会话？") }
                }
                (true, false) => {
                    if crate::ui::i18n::is_en() { format!("Stop {pane} task?") }
                    else { format!("终止 {pane} 前台任务？") }
                }
                _ => {
                    if crate::ui::i18n::is_en() { format!("Close {pane}? {reason}") }
                    else { format!("关闭 {pane}？{reason}") }
                }
            };
            (label, STATUS_AMBER)
        }
        Banner::PendingCloseConfirm { pane, running, .. } => {
            actions.push((crate::ui::i18n::t("Enter 关闭", "Enter Close").into(), Hit::BannerConfirm));
            let lbl = if crate::ui::i18n::is_en() {
                format!("Close {pane} · {running}?")
            } else {
                format!("关闭 {pane} · {running}？")
            };
            (lbl, STATUS_AMBER)
        }
    };
    if !actions.is_empty() && !matches!(banner, Banner::PendingFix { .. }) {
        actions.push((crate::ui::i18n::t("Esc 取消", "Esc Cancel").into(), Hit::BannerCancel));
    }
    let mut buttons = Vec::new();
    for (label, target) in &actions {
        let label = if compact {
            label
                .strip_prefix("Enter ")
                .or_else(|| label.strip_suffix(" 取消"))
                .unwrap_or(label)
        } else {
            label
        };
        let limit = if matches!(target, Hit::FixCandidate(_)) {
            ((budget - 60.) / actions.len() as f32 - 5.).clamp(38., 156.)
        } else {
            156.
        };
        let width = (atlas.measure_text_width(label, 11., false) + 14.).min(limit);
        if x - width < left + 48. {
            break;
        }
        x -= width + 5.;
        buttons.push((label, target, width));
    }
    let room = (x - left).max(0.);
    let w = atlas.measure_text_width(&text, 11.5, false).min(room);
    if w > 0. {
        layer.push_text(
            atlas,
            &text,
            x - w,
            text_y_centered(cy - 10., 20., 11.5),
            11.5,
            color,
            1.,
            false,
            false,
            Some(w + 1.),
        );
    }
    let used = right - x + w + 10.;
    for (label, target, width) in buttons {
        x += 5.;
        let rect = [x, cy - 10., width, 20.];
        let hover = point_in_rect(ui.hover_pos, rect);
        let cancel = matches!(target, Hit::BannerCancel);
        let tint = if cancel { TEXT_SECONDARY } else { color };
        layer.push_rounded_rect(
            x,
            cy - 10.,
            width,
            20.,
            5.,
            if cancel {
                rgba_hex(if hover { BG_HOVER } else { BG_L3 }, 0.85)
            } else {
                rgba_hex(tint, if hover { 0.28 } else { 0.16 })
            },
            0.75,
            if cancel {
                rgba_hex(BORDER_SUBTLE, 0.95)
            } else {
                rgba_hex(tint, if hover { 0.65 } else { 0.4 })
            },
        );
        layer.push_text(
            atlas,
            label,
            x + 7.,
            text_y_centered(cy - 10., 20., 11.),
            11.,
            tint,
            1.,
            false,
            false,
            Some(width - 12.),
        );
        hits.push(HitRegion {
            rect,
            target: target.clone(),
        });
        x += width;
    }
    used.min(budget.max(0.))
}

#[test]
fn pending_confirmation_supersedes_result_and_stays_in_one_row() {
    use super::cockpit::InlineBanner;
    let mut atlas = GlyphAtlas::new(13.5);
    let mut ui = UiState::default();
    ui.dock_result = ResultHint::new("failed");
    ui.queued_inputs = 2;
    ui.inline_banner = Some(InlineBanner::ManualClose {
        pane: nlsh_core::PaneId(1),
        reason: "关闭最后一个面板将结束会话".into(),
        ends_session: true,
    });
    for width in [189., 270., 800.] {
        let mut layer = DrawLayer::default();
        let mut hits = vec![];
        let used = tail(&mut layer, &mut atlas, &ui, &mut hits, 900., 80., width);
        assert!(used <= width);
        assert_eq!(hits.len(), 2);
        for h in hits {
            assert!(h.rect[0] >= 900. - used && h.rect[0] + h.rect[2] <= 900.1);
            assert_eq!(h.rect[1] + h.rect[3] / 2., 80.);
        }
        assert!(layer
            .glyphs
            .iter()
            .all(|g| g.rect[0] >= 900. - used - 1. && g.rect[1] >= 67. && g.rect[1] < 93.));
    }
}
