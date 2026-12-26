use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_command_dock(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    layout: &LayoutTree,
    focused_rec: Option<&nlsh_layout::PaneRecord>,
    ui: &UiState,
    is_tui_sleep: bool,
    dock_y: f32,
    dock_h: f32,
    w: f32,
    hits: &mut Vec<HitRegion>,
) -> [f32; 4] {
    let mut ime_cursor_rect = [80.0, dock_y + 14.0, 2.0, 20.0];
    if !ui.model_available {
        if ui.inline_banner.is_some() {
            // No command dock. Keep manual close confirmation clickable over the workspace.
            let layer = draw.add_layer(None);
            let width = (w - 24.).clamp(0., 560.);
            let y = TOP_BAR_H + 132.;
            layer.push_drop_shadow(w - width - 12., y, width, 36., 9., 16., 6., rgba_hex(0, 0.5));
            layer.push_gradient_rect(
                w - width - 12.,
                y,
                width,
                36.,
                9.,
                rgba_hex(BG_L3, 0.99),
                rgba_hex(BG_L2, 0.99),
                1.,
                rgba_hex(BORDER_STRONG, 0.95),
                0.08,
            );
            crate::ui::dock_status::tail(layer, atlas, ui, hits, w-20., y+18., width-16.);
        } else if ui.hints.visible.is_some() {
            let layer=draw.add_layer(None);
            layer.push_rect(0.,dock_y-32.,w,32.,rgba_hex(BG_L0,0.98));
            dock_hint(layer,atlas,ui,0,[12.,dock_y-32.,w-24.,32.]);
        }
        return ime_cursor_rect;
    }
    let layer = draw.add_layer(None);
    layer.push_rect(0.0, dock_y, w, dock_h, rgba_hex(BG_L0, 1.0));

    if crate::ui::menu::Menu::current(ui).is_some() {return ime_cursor_rect;}
    hits.push(HitRegion {
        rect: [0.0, dock_y, w, dock_h],
        target: HitTarget::DockArea,
    });

    if is_tui_sleep {
        let rec_ag = focused_rec.map(|r| r.agent.as_str()).unwrap_or("tui");
        let rec_col = focused_rec
            .map(|r| agent_color(r.agent))
            .unwrap_or(ACCENT_SPAWN);
        layer.push_rounded_rect(
            PANE_GAP,
            dock_y + (dock_h - 6.0) * 0.5,
            6.0,
            6.0,
            3.0,
            rgba_hex(rec_col, 0.9),
            0.0,
            [0.0; 4],
        );
        let status = crate::ui::dock_status::tail(layer, atlas, ui, hits, w-PANE_GAP-8.,
            dock_y+dock_h/2., w-62.);
        let available = (w - (status + 40.).max(170.)).max(0.);
        let locked = ui.locked_panes.contains(&layout.focused);
        let first = layer.glyphs.len();
        let msg = if locked {
            if crate::ui::i18n::is_en() {
                format!("Locked · {} ({})", layout.focused, rec_ag)
            } else {
                format!("锁定 · {} ({})", layout.focused, rec_ag)
            }
        } else if crate::ui::i18n::is_en() {
            format!("Direct · {} ({})", layout.focused, rec_ag)
        } else {
            format!("直通 · {} ({})", layout.focused, rec_ag)
        };
        layer.push_text(
            atlas,
            &msg,
            PANE_GAP + 12.0,
            text_y_centered(dock_y, dock_h, 11.5),
            11.5,
            TEXT_MUTED,
            1.0,
            false,
            false,
            Some(available),
        );
        dock_hint(layer, atlas, ui, first, [PANE_GAP + 12., dock_y, available, dock_h]);
        if status > 0. {return ime_cursor_rect;}
        let wake_lbl = if locked {
            crate::ui::i18n::t("Alt+M 解锁", "Alt+M Unlock")
        } else {
            crate::ui::i18n::t("Alt+Space 指令栏", "Alt+Space Dock")
        };
        let ww = atlas.measure_text_width(wake_lbl, 11.0, false) + 16.0;
        let wr = [w - ww - PANE_GAP, dock_y + PANE_GAP, ww, 22.0];
        if locked { hits.push(HitRegion { rect: wr, target: HitTarget::ShortcutLock }); }
        layer.push_rounded_rect(
            wr[0],
            wr[1],
            wr[2],
            wr[3],
            6.0,
            rgba_hex(BG_L2, 0.92),
            0.75,
            rgba_hex(BORDER_SUBTLE, 0.95),
        );
        layer.push_text(
            atlas,
            wake_lbl,
            wr[0] + 8.0,
            text_y_centered(wr[1], wr[3], 11.0),
            11.0,
            TEXT_SECONDARY,
            1.0,
            false,
            false,
            None,
        );
        return ime_cursor_rect;
    }

    // 一体化圆角命令行框
    let bar_x = PANE_GAP;
    let bar_y = dock_y + PANE_GAP;
    let bar_w = w - 2.0 * PANE_GAP;
    let bar_h = dock_h - 2.0 * PANE_GAP;
    let dock_focused = ui.dock_focused();

    let (mode_col, mode_lbl, mode_icon) = match ui.input_mode {
        InputMode::Auto => match ui.live_route_hint {
            None => (TEXT_SECONDARY, crate::ui::i18n::t("自动", "Auto"), ModeIcon::Auto),
            Some(LiveRouteHint::Bash) => (ACCENT_BASH, crate::ui::i18n::t("终端", "Shell"), ModeIcon::Shell),
            Some(LiveRouteHint::Nl) => (ACCENT_NL, crate::ui::i18n::t("智能", "AI"), ModeIcon::Ai),
            Some(LiveRouteHint::Spawn) => (ACCENT_SPAWN, crate::ui::i18n::t("面板", "Pane"), ModeIcon::Agent),
        },
        InputMode::ForceBash => (ACCENT_BASH, crate::ui::i18n::t("命令", "Bash"), ModeIcon::Shell),
        InputMode::ForceNl => (ACCENT_NL, crate::ui::i18n::t("智能", "AI"), ModeIcon::Ai),
    };

    let mode_col = if dock_focused { mode_col } else { TEXT_MUTED };
    if dock_focused {
        layer.push_shadow(bar_x, bar_y, bar_w, bar_h, 10.0, 7.0, rgba_hex(ACCENT_PRIMARY, 0.11));
    }
    let dock_border = if dock_focused {
        lerp_rgba(rgba_hex(BORDER_STRONG, 0.9), rgba_hex(ACCENT_PRIMARY, 0.85), 0.58)
    } else {
        rgba_hex(BORDER_SUBTLE, 0.82)
    };
    layer.push_gradient_rect(
        bar_x,
        bar_y,
        bar_w,
        bar_h,
        10.0,
        rgba_hex(if dock_focused { BG_L1_FOCUSED } else { BG_L1 }, 1.0),
        rgba_hex(BG_PANE_UNFOCUSED, 1.0),
        if dock_focused { 1.25 } else { 1.0 },
        dock_border,
        if dock_focused { 0.075 } else { 0.035 },
    );

    // 框内左侧：矢量图标 + 简洁短标签受光模式胶囊 + 目标标识 + 细竖线
    let mut dx = bar_x + 8.0;
    let chip_h = 22.0;
    let chip_y = bar_y + (bar_h - chip_h) * 0.5;
    let icon_space = 15.0;
    let lw = atlas.measure_text_width_bold(mode_lbl, 11.0, false, true);
    let mode_w = (8.0 + icon_space + lw + 9.0).max(52.0);
    let mode_r = [dx, chip_y, mode_w, chip_h];
    let mode_hov = point_in_rect(ui.hover_pos, mode_r);
    layer.push_gradient_rect(
        mode_r[0],
        mode_r[1],
        mode_r[2],
        mode_r[3],
        6.0,
        rgba_hex(mode_col, if mode_hov { 0.26 } else { 0.17 }),
        rgba_hex(mode_col, if mode_hov { 0.16 } else { 0.09 }),
        0.75,
        rgba_hex(mode_col, if dock_focused { 0.42 } else { 0.22 }),
        if dock_focused { 0.055 } else { 0.0 },
    );
    draw_mode_icon(
        layer,
        dx + 12.5,
        chip_y + chip_h * 0.5,
        mode_icon,
        rgba_hex(mode_col, if dock_focused { 0.98 } else { 0.8 }),
    );
    layer.push_text(
        atlas,
        mode_lbl,
        dx + 8.0 + icon_space,
        text_y_centered(chip_y, chip_h, 11.0),
        11.0,
        mode_col,
        1.0,
        false,
        true,
        None,
    );
    hits.push(HitRegion {
        rect: mode_r,
        target: HitTarget::ModePill,
    });
    dx += mode_w + 8.0;

    let agent = focused_rec.map_or(AgentKind::Shell, |r| r.agent);
    dx += pane_badge(
        layer, atlas, layout.focused, [dx, bar_y + bar_h * 0.5],
        if dock_focused { focus_edge_color(agent) } else { TEXT_MUTED }, dock_focused, 1.0,
    ) + 9.0;
    layer.push_rect(
        dx,
        bar_y + 11.0,
        1.0,
        16.0,
        rgba_hex(BORDER_SUBTLE, 0.7),
    );
    dx += 10.0;

    let right = bar_x + bar_w - 14.;
    let result_w = crate::ui::dock_status::tail(layer, atlas, ui, hits, right,
        bar_y + bar_h / 2., (right - dx - 36.).max(0.));
    let input_avail = (bar_x + bar_w - dx - 12.0-result_w).max(12.0);
    let text_x = dx;
    let text_y = text_y_centered(bar_y, bar_h, 13.5);
    let byte_pos = ui.dock_cursor_byte.min(ui.dock_text.len());
    let before = &ui.dock_text[..byte_pos];
    let after = &ui.dock_text[byte_pos..];
    // Keep long drafts and IME composition inside the space before the result.
    let layer = draw.add_layer(Some([
        (text_x-4.).max(0.) as u32, bar_y as u32, (input_avail+4.).ceil() as u32, bar_h as u32,
    ]));
    let first = layer.glyphs.len();
    let preedit_str = ui
        .ime_preedit
        .as_ref()
        .filter(|_| dock_focused && ui.projects.editor.is_none())
        .map(|(s, _)| s.as_str())
        .unwrap_or("");

    if ui.dock_text.is_empty() && preedit_str.is_empty() {
        layer.push_text(
            atlas,
            if input_avail < 70. { "" } else { crate::ui::i18n::t("输入指令…", "Type a command…") },
            text_x,
            text_y_centered(bar_y, bar_h, 12.0),
            12.0,
            TEXT_MUTED,
            0.8,
            false,
            false,
            Some(input_avail),
        );
        if dock_focused {
            layer.push_rounded_rect(text_x - 3.0, text_y + 0.5, 2.0, 17.0, 1.0, rgba_hex(ACCENT_PRIMARY, 1.0), 0.0, [0.0; 4]);
        }
        ime_cursor_rect = [text_x, text_y, 2.0, 18.0];
    } else {
        let mut cx = text_x;
        if !before.is_empty() {
            let bw = layer.push_text(
                atlas,
                before,
                cx,
                text_y,
                13.5,
                TEXT_PRIMARY,
                1.0,
                true,
                false,
                None,
            );
            cx += bw;
        }
        if !preedit_str.is_empty() {
            let pw = layer.push_text(
                atlas,
                preedit_str,
                cx,
                text_y,
                13.5,
                ACCENT_SPAWN,
                1.0,
                true,
                false,
                None,
            );
            layer.push_rect(
                cx,
                text_y + 17.5,
                pw.max(4.0),
                1.5,
                rgba_hex(ACCENT_SPAWN, 1.0),
            );
            cx += pw;
        }
        let overflow=(cx+3.-text_x-input_avail).max(0.);
        if overflow>0. {
            for g in &mut layer.glyphs { g.rect[0]-=overflow; }
            for r in &mut layer.rects { r.rect[0]-=overflow; }
            cx-=overflow;
        }
        if dock_focused {
            layer.push_rounded_rect(cx, text_y + 0.5, 2.0, 17.0, 1.0, rgba_hex(ACCENT_PRIMARY, 1.0), 0.0, [0.0; 4]);
        }
        ime_cursor_rect = [cx, text_y, 2.0, 18.0];
        if !after.is_empty() {
            layer.push_text(
                atlas,
                after,
                cx + 2.0,
                text_y,
                13.5,
                TEXT_PRIMARY,
                1.0,
                true,
                false,
                Some((text_x + input_avail - cx).max(0.0)),
            );
        }
    }

    if !dock_focused {
        dock_hint(layer, atlas, ui, first, [text_x, bar_y, input_avail, bar_h]);
    }
    if let Some((pre, Some((pos, _)))) = &ui.ime_preedit {
        if dock_focused {
            ime_cursor_rect[0] -= atlas.measure_text_width(pre.get(*pos..).unwrap_or(""), 13.5, true);
        }
    }
    ime_cursor_rect[0] = ime_cursor_rect[0].clamp(text_x, text_x + input_avail - 2.);
    ime_cursor_rect
}

#[derive(Clone, Copy)]
enum ModeIcon {
    Auto,
    Shell,
    Ai,
    Agent,
}

fn draw_mode_icon(layer: &mut DrawLayer, cx: f32, cy: f32, kind: ModeIcon, color: [f32; 4]) {
    let soft = [color[0], color[1], color[2], color[3] * 0.45];
    match kind {
        ModeIcon::Auto => {
            // 极简路由环 + 中心微点
            layer.push_rounded_rect(cx - 5.0, cy - 5.0, 10.0, 10.0, 5.0, [0.0; 4], 1.15, color);
            layer.push_rounded_rect(cx - 1.75, cy - 1.75, 3.5, 3.5, 1.75, color, 0.0, [0.0; 4]);
        }
        ModeIcon::Shell => {
            // 迷你终端 >_ 提示符
            for i in -3i32..=3 {
                let d = i as f32;
                let px = cx - 2.0 - d.abs() * 0.85;
                layer.push_rect(px - 0.6, cy + d * 0.85 - 0.6, 1.25, 1.25, color);
            }
            layer.push_rect(cx + 0.5, cy + 2.6, 4.2, 1.25, color);
        }
        ModeIcon::Ai => {
            // 精致 AI 四角星芒（Sparkle）
            for s in 0..=8 {
                let t = (s as f32 / 8.0) * 2.0 - 1.0; // -1..1
                let thick = ((1.0 - t.abs()) * 2.4).max(1.0);
                layer.push_rounded_rect(
                    cx + t * 4.2 - thick * 0.5,
                    cy - thick * 0.5,
                    thick,
                    thick,
                    thick * 0.4,
                    color,
                    0.0,
                    [0.0; 4],
                );
                layer.push_rounded_rect(
                    cx - thick * 0.5,
                    cy + t * 4.6 - thick * 0.5,
                    thick,
                    thick,
                    thick * 0.4,
                    color,
                    0.0,
                    [0.0; 4],
                );
            }
            layer.push_rounded_rect(cx + 3.2, cy - 4.6, 2.0, 2.0, 1.0, soft, 0.0, [0.0; 4]);
        }
        ModeIcon::Agent => {
            // 多面板指挥舱徽章（主块 + 右侧双副格）
            layer.push_rounded_rect(cx - 5.0, cy - 4.5, 4.6, 9.0, 1.3, color, 0.0, [0.0; 4]);
            layer.push_rounded_rect(cx + 0.6, cy - 4.5, 4.4, 3.8, 1.2, [0.0; 4], 1.15, color);
            layer.push_rounded_rect(cx + 0.6, cy + 0.6, 4.4, 3.9, 1.2, soft, 1.1, color);
        }
    }
}

fn dock_hint(layer: &mut DrawLayer, atlas: &mut GlyphAtlas, ui: &UiState, first: usize, rect: [f32;4]) {
    let Some(prefix) = ui.hints.visible else {return};
    let [x,y,w,h] = rect;
    if w < 48. || !matches!(ui.focus_target, FocusTarget::PaneTerminal(_)) {return;}
    let alpha = ui.hints.opacity;
    for glyph in &mut layer.glyphs[first..] { glyph.color[3] *= (1. - alpha * 2.).max(0.); }
    if alpha > 0.5 {
        let narrow = atlas.measure_text_width(prefix.text(false), 11.5, false) > w;
        layer.push_text(atlas, prefix.text(narrow), x, text_y_centered(y,h,11.5), 11.5,
            TEXT_MUTED, (alpha * 2. - 1.) * 0.95, false, false, Some(w));
    }
}
