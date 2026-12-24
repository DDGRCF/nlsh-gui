use super::*;

pub(super) fn global_ids(snapshot: &LayoutSnapshot) -> Vec<PaneId> {
    let mut ids: Vec<_> = snapshot.all_rects.keys().copied().collect();
    ids.sort_unstable_by_key(|id| id.0);
    ids
}

// Reserve space for the position and overflow before choosing a stable window.
fn window(count: usize, active: usize, width: f32) -> std::ops::Range<usize> {
    let slots = if width >= count as f32 * 132. {
        count
    } else {
        (((width - 50.) / 132.).floor() as usize).clamp(1, count)
    };
    let start = active.saturating_sub(slots / 2).min(count - slots);
    start..start + slots
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    registry: &PaneRegistry,
    ids: Vec<PaneId>,
    current: PaneId,
    [left, y, width, height]: [f32; 4],
    alpha: f32,
    hits: &mut Vec<HitRegion>,
) {
    let Some(active) = ids.iter().position(|&id| id == current) else {
        return;
    };
    let count = ids.len();
    let middle = y + height / 2.;
    let ty = text_y_centered(y, height, 11.5);
    let position = format!("{}/{}", active + 1, count);
    let pos_width = atlas.measure_text_width(&position, 11.5, false) + 18.;
    if width < pos_width {
        return;
    }
    let available = width - pos_width;
    let pos = [left + available, middle - 11., pos_width, 22.];
    let color = if point_in_rect(ui.hover_pos, pos) {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    layer.push_text(
        atlas,
        &position,
        pos[0] + 9.,
        ty,
        11.5,
        color,
        alpha,
        false,
        false,
        None,
    );
    hits.push(HitRegion {
        rect: pos,
        target: HitTarget::PaneList(current),
    });
    let range = window(count, active, available);
    let extra = count - range.len();
    let mut space = available;
    if extra > 0 {
        let label = format!("+{extra}");
        let mw = atlas.measure_text_width(&label, 11.5, false) + 18.;
        if space < mw {
            return;
        }
        space -= mw;
        let r = [left + space, middle - 11., mw, 22.];
        let omitted = || {
            ids.iter()
                .enumerate()
                .filter(|(i, _)| !range.contains(i))
                .map(|(_, id)| *id)
        };
        let Some(first) = omitted().next() else {
            return;
        };
        let unread = omitted().any(|id| ui.notices.unread(id));
        let hover = point_in_rect(ui.hover_pos, r);
        layer.push_rounded_rect(
            r[0],
            r[1],
            mw,
            22.,
            5.,
            rgba_hex(if hover { BG_HOVER } else { BG_L3 }, alpha * 0.85),
            0.75,
            rgba_hex(BORDER_SUBTLE, alpha * 0.9),
        );
        layer.push_text(
            atlas,
            &label,
            r[0] + 9.,
            ty,
            11.5,
            if unread { ACCENT_BASH } else { TEXT_SECONDARY },
            alpha,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::PaneList(first),
        });
    }
    let step = (space / range.len() as f32).min(236.);
    if step < 40. {
        return;
    }
    for (index, &id) in ids[range].iter().enumerate() {
        let Some(rec) = registry.get(id) else {
            continue;
        };
        let selected = current == id;
        let x = left + step * index as f32;
        let rect = [x, middle - 12., step - 4., 24.];
        let hover = point_in_rect(ui.hover_pos, rect);
        if selected || hover {
            layer.push_gradient_rect(
                x,
                rect[1],
                rect[2],
                24.,
                6.,
                rgba_hex(if selected { BG_L2 } else { BG_HOVER }, alpha * if selected { 0.95 } else { 0.72 }),
                rgba_hex(if selected { BG_L1_FOCUSED } else { BG_L2 }, alpha * if selected { 0.9 } else { 0.65 }),
                if selected { 0.75 } else { 0.0 },
                if selected { rgba_hex(BORDER_SUBTLE, alpha * 0.9) } else { [0.; 4] },
                if selected { 0.045 } else { 0.0 },
            );
        }
        let accent = focus_edge_color(rec.agent);
        if selected {
            let ind_w = ((rect[2] - 16.) * 0.62).clamp(16., 64.);
            layer.push_rounded_rect(
                x + (rect[2] - ind_w) * 0.5,
                y + height - 2.5,
                ind_w,
                1.5,
                0.75,
                rgba_hex(accent, alpha * 0.88),
                0.,
                [0.; 4],
            );
        }
        if ui.notices.unread(id) {
            layer.push_rounded_rect(
                x + 5.,
                middle - 5.,
                10.,
                10.,
                5.,
                rgba_hex(ACCENT_BASH, 0.12 * alpha),
                1.,
                rgba_hex(ACCENT_BASH, alpha),
            );
        }
        let dot = if rec.activity == AgentActivity::Idle {
            TEXT_MUTED
        } else {
            activity_color(rec.activity)
        };
        layer.push_rounded_rect(
            x + 7.5,
            middle - 2.5,
            5.,
            5.,
            2.5,
            rgba_hex(dot, alpha),
            0.,
            [0.; 4],
        );
        let mut tx = x + 18.;
        if step >= 29. + badge_width(id) {
            tx += pane_badge(layer, atlas, id, [tx, middle], accent, selected, alpha) + 6.;
        }
        let end = x + step - 10.;
        let name = friendly_agent_name(rec.agent);
        let title = session_title(rec).unwrap_or_default();
        if end - tx > 16. {
            if draw_agent_mark(layer, atlas, rec.agent, ui.ascii_icons, [tx,middle], 14., alpha) {
                tx += 21.;
            } else {
                tx += layer.push_text(atlas,name,tx,ty,11.5,
                    if selected || hover { TEXT_PRIMARY } else { TEXT_SECONDARY },
                    alpha,false,true,Some(end-tx)) + 7.;
            }
        }
        if end - tx > 22. && !title.is_empty() {
            layer.push_text(
                atlas,
                title,
                tx,
                ty,
                11.5,
                if selected { TEXT_SECONDARY } else { TEXT_MUTED },
                alpha,
                false,
                false,
                Some(end - tx),
            );
        }
        hits.push(HitRegion {
            rect,
            target: HitTarget::TopPanePill(id),
        });
    }
}

#[test]
fn active_tab_always_fits() {
    for count in 1..40 {
        for active in 0..count {
            for width in [0., 80., 260., 600., 1200., 4000.] {
                let range = window(count, active, width);
                assert!(range.contains(&active) && range.end <= count);
                if width >= count as f32 * 132. {
                    assert_eq!(range, 0..count);
                }
            }
        }
    }
}
