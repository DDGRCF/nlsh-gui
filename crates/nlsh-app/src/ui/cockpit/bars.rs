use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_top_bar(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    layout: &LayoutTree,
    snap: &LayoutSnapshot,
    registry: &PaneRegistry,
    ui: &UiState,
    w: f32,
    hits: &mut Vec<HitRegion>,
) {
    let layer = draw.add_layer(None);
    layer.push_gradient_rect(
        0.0,
        0.0,
        w,
        TOP_BAR_H,
        0.0,
        rgba_hex(BG_PANE_UNFOCUSED, 1.0),
        rgba_hex(BG_L0, 1.0),
        0.0,
        [0.0; 4],
        0.0,
    );
    layer.push_rect(0.0, TOP_BAR_H - 1.0, w, 1.0, rgba_hex(BORDER_SUBTLE, 0.7));

    let mut rx = crate::ui::chrome::draw(layer, atlas, ui, w);
    if ui.model_loading && w > 560. {
        let label = crate::ui::i18n::t("AI 加载", "AI…");
        rx -= atlas.measure_text_width(label, 11., false) + 10.;
        layer.push_text(
            atlas,
            label,
            rx,
            text_y_centered(0., TOP_BAR_H, 11.),
            11.,
            TEXT_SECONDARY,
            1.,
            false,
            false,
            None,
        );
    }
    let btn_h = 24.0;
    let btn_y = (TOP_BAR_H - btn_h) * 0.5;
    let help_r = [rx - 24.0, btn_y, 24.0, btn_h];
    let help_hov = point_in_rect(ui.hover_pos, help_r);
    if ui.help_overlay_open || help_hov {
        layer.push_rounded_rect(
            help_r[0],
            help_r[1],
            help_r[2],
            help_r[3],
            6.0,
            rgba_hex(
                if ui.help_overlay_open {
                    BG_L2
                } else {
                    BG_HOVER
                },
                1.0,
            ),
            0.0,
            [0.0; 4],
        );
    }
    let q_col = if ui.help_overlay_open {
        ACCENT_PRIMARY
    } else if help_hov {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    layer.push_rounded_rect(
        help_r[0] + 5.0,
        TOP_BAR_H * 0.5 - 7.0,
        14.0,
        14.0,
        7.0,
        [0.0; 4],
        1.2,
        rgba_hex(q_col, if ui.help_overlay_open || help_hov { 0.95 } else { 0.82 }),
    );
    let qw = atlas.measure_text_width_bold("?", 9.5, false, true);
    layer.push_text(
        atlas,
        "?",
        help_r[0] + (help_r[2] - qw) * 0.5,
        text_y_centered(btn_y, btn_h, 9.5) - 0.5,
        9.5,
        q_col,
        1.0,
        false,
        true,
        None,
    );
    hits.push(HitRegion {
        rect: help_r,
        target: HitTarget::HelpToggle,
    });
    rx = help_r[0] - 6.0;
    let locked = ui.locked_panes.contains(&layout.focused);
    for target in [
        HitTarget::Settings,
        HitTarget::NoticeToggle,
        HitTarget::ShortcutLock,
        HitTarget::AgentMenuBtn,
    ] {
        if rx < 100.
            || (rx < 158. && matches!(target, HitTarget::Settings | HitTarget::ShortcutLock))
        {
            continue;
        }
        // 看板顶栏入口：有待审批/待回答/报错/未读且宽度充裕时，展开为紧凑微状态胶囊。
        if matches!(target, HitTarget::NoticeToggle) {
            let sum = ui.notices.global_summary();
            let mut chips: Vec<(u32, String)> = Vec::new();
            if sum.approvals > 0 {
                chips.push((STATUS_ORANGE, sum.approvals.to_string()));
            }
            if sum.questions > 0 {
                chips.push((ACCENT_BASH, sum.questions.to_string()));
            }
            if sum.errors > 0 {
                chips.push((STATUS_RED, sum.errors.to_string()));
            }
            let unread_cnt = sum.unread.max(if sum.action_total() == 0 { ui.notices.count() } else { 0 });
            if unread_cnt > 0 {
                chips.push((STATUS_GREEN, unread_cnt.to_string()));
            }
            if !chips.is_empty() && rx > 280. {
                let mut chips_w = 0.0_f32;
                for (_, s) in &chips {
                    chips_w += 10.0 + atlas.measure_text_width_bold(s, 10.5, true, true) + 6.0;
                }
                let pill_w = 26.0 + chips_w + 4.0;
                rx -= pill_w + 2.0;
                let r = [rx, btn_y, pill_w, btn_h];
                let hover = point_in_rect(ui.hover_pos, r);
                let active = ui.notices.open;
                let lead_col = chips[0].0;
                let tint = if active { ACCENT_PRIMARY } else if hover { TEXT_PRIMARY } else { lead_col };
                layer.push_rounded_rect(
                    r[0],
                    r[1],
                    r[2],
                    r[3],
                    6.0,
                    rgba_hex(
                        if active { ACCENT_PRIMARY } else { lead_col },
                        if active { 0.20 } else if hover { 0.18 } else { 0.11 },
                    ),
                    0.75,
                    rgba_hex(
                        if active { ACCENT_PRIMARY } else { lead_col },
                        if active || hover { 0.48 } else { 0.28 },
                    ),
                );
                let (bx, by) = (r[0] + 13.0, TOP_BAR_H * 0.5);
                let ink = rgba_hex(tint, 1.0);
                let clear = [0.0; 4];
                layer.push_rounded_rect(bx - 4.5, by - 5.5, 9.0, 9.0, 3.5, clear, 1.25, ink);
                layer.push_rounded_rect(bx - 6.0, by + 2.8, 12.0, 1.4, 0.7, ink, 0.0, clear);
                layer.push_rounded_rect(bx - 1.4, by + 5.4, 2.8, 1.4, 0.7, ink, 0.0, clear);
                let mut cx = r[0] + 25.0;
                for (col, s) in &chips {
                    layer.push_rounded_rect(cx, by - 3.0, 6.0, 6.0, 3.0, rgba_hex(*col, 1.0), 0.0, clear);
                    cx += 9.0;
                    let sw = atlas.measure_text_width_bold(s, 10.5, true, true);
                    layer.push_text(
                        atlas,
                        s,
                        cx,
                        text_y_centered(btn_y, btn_h, 10.5),
                        10.5,
                        if active || hover { TEXT_PRIMARY } else { *col },
                        1.0,
                        true,
                        true,
                        None,
                    );
                    cx += sw + 7.0;
                }
                hits.push(HitRegion { rect: r, target });
                continue;
            }
        }
        rx -= 30.;
        let r = [rx, btn_y, 28., btn_h];
        let hover = point_in_rect(ui.hover_pos, r);
        let active = match target {
            HitTarget::ShortcutLock => locked,
            HitTarget::Settings => ui.settings.is_some(),
            HitTarget::NoticeToggle => ui.notices.open,
            _ => ui.agent_menu_open,
        };
        let tint = if active {
            ACCENT_PRIMARY
        } else if hover {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        if active || hover {
            layer.push_rounded_rect(rx, btn_y, 28., btn_h, 6., rgba_hex(tint, 0.13), 0., [0.; 4]);
        }
        let (x, y) = (rx + 14., TOP_BAR_H * 0.5);
        let ink = rgba_hex(tint, 1.);
        let clear = [0.; 4];
        match target {
            HitTarget::Settings => {
                for (dy, dx) in [(-4., -2.), (0., 3.), (4., -3.)] {
                    layer.push_rect(x - 6., y + dy, 12., 1., ink);
                    layer.push_rounded_rect(x + dx - 1.5, y + dy - 1., 3., 3., 1.5, ink, 0., clear);
                }
            }
            HitTarget::ShortcutLock => {
                let top = if locked { y - 7. } else { y - 8. };
                layer.push_rounded_rect(x - 4., top, 8., 9., 4., clear, 1.35, ink);
                let bg = rgba_hex(BG_L0, 1.);
                if !locked {
                    layer.push_rect(x + 2., y - 3., 4., 4., bg);
                }
                layer.push_rounded_rect(
                    x - 6.,
                    y - 1.,
                    12.,
                    8.,
                    2.,
                    if locked { ink } else { bg },
                    1.35,
                    ink,
                );
                layer.push_rect(x - 0.75, y + 1.5, 1.5, 3., if locked { bg } else { ink });
            }
            HitTarget::NoticeToggle => {
                layer.push_rounded_rect(x - 5., y - 6., 10., 10., 4., clear, 1.3, ink);
                layer.push_rounded_rect(x - 7., y + 3., 14., 1.5, 0.75, ink, 0., clear);
                layer.push_rounded_rect(x - 1.5, y + 6., 3., 1.5, 0.75, ink, 0., clear);
                let sum = ui.notices.global_summary();
                let dot_col = if sum.approvals > 0 {
                    Some(STATUS_ORANGE)
                } else if sum.questions > 0 {
                    Some(ACCENT_BASH)
                } else if sum.errors > 0 {
                    Some(STATUS_RED)
                } else if sum.unread > 0 || ui.notices.count() > 0 {
                    Some(STATUS_GREEN)
                } else {
                    None
                };
                if let Some(col) = dot_col {
                    layer.push_rounded_rect(
                        x + 2.,
                        y - 9.,
                        7.,
                        7.,
                        3.5,
                        rgba_hex(col, 1.),
                        1.,
                        rgba_hex(BG_L0, 1.),
                    );
                } else if ui.notices.muted {
                    for i in -6..=6 {
                        let d = i as f32;
                        layer.push_rect(x + d - 1., y - d - 1., 2., 2., ink);
                    }
                }
            }
            _ => {
                for (w, h) in [(12., 1.6), (1.6, 12.)] {
                    layer.push_rounded_rect(x - w / 2., y - h / 2., w, h, 0.8, ink, 0., clear);
                }
            }
        }
        hits.push(HitRegion { rect: r, target });
    }

    layout_history::buttons(layer, atlas, layout, ui, hits, &mut rx);

    // 左侧：侧栏、工程与运行入口。平铺时不重复列出面板。
    let sb_btn = [10.0, btn_y, 24.0, btn_h];
    let sb_hov = point_in_rect(ui.hover_pos, sb_btn);
    let sb_open = ui.sidebar_is_open();
    if sb_hov || sb_open {
        layer.push_rounded_rect(
            sb_btn[0],
            sb_btn[1],
            sb_btn[2],
            sb_btn[3],
            6.0,
            rgba_hex(if sb_hov { BG_HOVER } else { BG_L1 }, 1.0),
            0.0,
            [0.0; 4],
        );
    }
    let ic_col = if sb_hov { TEXT_PRIMARY } else { TEXT_SECONDARY };
    layer.push_rounded_rect(
        sb_btn[0] + 6.0,
        sb_btn[1] + 7.0,
        12.0,
        10.0,
        2.0,
        [0.0; 4],
        1.1,
        rgba_hex(ic_col, 0.9),
    );
    if sb_open {
        layer.push_rect(
            sb_btn[0] + 7.0,
            sb_btn[1] + 8.0,
            3.5,
            8.0,
            rgba_hex(ACCENT_PRIMARY, 0.45),
        );
    }
    layer.push_rect(
        sb_btn[0] + 10.5,
        sb_btn[1] + 7.0,
        1.0,
        10.0,
        rgba_hex(ic_col, 0.9),
    );
    hits.push(HitRegion {
        rect: sb_btn,
        target: HitTarget::SidebarToggle,
    });

    let mut lx = 40.0;
    if rx > 264. {
        let rect = [lx, btn_y, 58., btn_h];
        let hover = point_in_rect(ui.hover_pos, rect);
        layer.push_gradient_rect(
            lx,
            btn_y,
            58.,
            btn_h,
            6.,
            rgba_hex(if hover { BG_HOVER } else { BG_L2 }, if hover { 0.95 } else { 0.55 }),
            rgba_hex(if hover { BG_L3 } else { BG_L1 }, if hover { 0.95 } else { 0.45 }),
            0.75,
            rgba_hex(if hover { BORDER_STRONG } else { BORDER_SUBTLE }, 0.85),
            0.035,
        );
        layer.push_text(
            atlas,
            crate::ui::i18n::t("本地  ▾", "Local  ▾"),
            lx + 9.,
            text_y_centered(btn_y, btn_h, 11.5),
            11.5,
            TEXT_SECONDARY,
            1.,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect,
            target: HitTarget::Hosts,
        });
        lx += 61.;
    }
    if rx > 200. {
        let mut project = ui.projects.current.clone();
        while atlas.measure_text_width_bold(&project, 11.5, false, true) > 106. {
            project.pop();
        }
        if project != ui.projects.current {
            project.push('…');
        }
        let label = format!("{project}  ▾");
        let pw = atlas.measure_text_width_bold(&label, 11.5, false, true) + 20.;
        let rect = [lx, btn_y, pw, btn_h];
        let p_hov = point_in_rect(ui.hover_pos, rect);
        layer.push_gradient_rect(
            lx,
            btn_y,
            pw,
            btn_h,
            6.,
            rgba_hex(ACCENT_PRIMARY, if p_hov { 0.24 } else { 0.14 }),
            rgba_hex(ACCENT_PRIMARY, if p_hov { 0.14 } else { 0.08 }),
            0.75,
            rgba_hex(ACCENT_PRIMARY, if p_hov { 0.48 } else { 0.28 }),
            0.04,
        );
        layer.push_text(
            atlas,
            &label,
            lx + 10.,
            text_y_centered(btn_y, btn_h, 11.5),
            11.5,
            ACCENT_PRIMARY,
            1.,
            false,
            true,
            None,
        );
        hits.push(HitRegion {
            rect,
            target: HitTarget::Projects,
        });
        lx += pw + 8.;
    }
    let cwd = ui
        .explorer
        .directory
        .as_deref()
        .or_else(|| registry.get(layout.focused).map(|rec| rec.cwd.as_str()));
    if cwd.is_some_and(|cwd| ui.runs.matches(cwd, &ui.projects.current)) {
        crate::ui::controller::runner::toolbar(layer, atlas, ui, layout, hits, &mut lx, rx);
    }
    let max_lx = rx - 42.;
    if let Some(id) = layout.zoomed {
        let label = crate::ui::i18n::t("还原", "Unzoom");
        let width = atlas.measure_text_width(label, 11.5, false) + 16.;
        if lx + width <= max_lx {
            let rect = [lx, btn_y, width, btn_h];
            let color = if point_in_rect(ui.hover_pos, rect) {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            };
            layer.push_text(
                atlas,
                label,
                lx + 8.,
                text_y_centered(btn_y, btn_h, 11.5),
                11.5,
                color,
                1.,
                false,
                false,
                None,
            );
            hits.push(HitRegion {
                rect,
                target: HitTarget::PaneZoom(id),
            });
            lx += width + 8.;
        }
        // A zoomed stack keeps its own rows. The workspace's other panes
        // remain accessible from the toolbar instead of displacing a row.
        if snap
            .stack_bars
            .iter()
            .any(|s| s.panes.contains(&id) && s.panes.len() < snap.all_rects.len())
        {
            zoom_tabs::render(
                layer,
                atlas,
                ui,
                registry,
                zoom_tabs::global_ids(snap),
                id,
                [lx, 0., max_lx - lx, TOP_BAR_H],
                1.,
                hits,
            );
        }
        return;
    }
    if let Some(&first) = layout.hidden.last() {
        let label = if crate::ui::i18n::is_en() {
            format!("Hidden {}", layout.hidden.len())
        } else {
            format!("后台 {}", layout.hidden.len())
        };
        let width = atlas.measure_text_width(&label, 11.5, false) + 16.;
        if lx + width <= max_lx {
            let rect = [lx, btn_y, width, btn_h];
            let color = if point_in_rect(ui.hover_pos, rect) {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            };
            layer.push_text(
                atlas,
                &label,
                lx + 8.,
                text_y_centered(btn_y, btn_h, 11.5),
                11.5,
                color,
                1.,
                false,
                false,
                None,
            );
            hits.push(HitRegion {
                rect,
                target: HitTarget::PaneList(first),
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_pane_header_actions(
    layer: &mut DrawLayer,
    _atlas: &mut GlyphAtlas,
    pane_id: PaneId,
    cur_y: f32,
    mut right_edge: f32,
    is_zoomed: bool,
    floating: bool,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Vec<HitRegion>,
) -> f32 {
    let btn_sz = 20.0;
    let btn_y = cur_y + (PANE_HEADER_H - btn_sz) * 0.5;

    // 1. 关闭按钮 ×（矢量绘制，与旁边控制图标线宽一致）
    {
        right_edge -= btn_sz;
        let r = [right_edge, btn_y, btn_sz, btn_sz];
        let hov = point_in_rect(hover_pos, r);
        if hov {
            layer.push_rounded_rect(
                r[0],
                r[1],
                r[2],
                r[3],
                5.0,
                rgba_hex(STATUS_RED, 0.18),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_cross(
            r[0] + btn_sz * 0.5,
            r[1] + btn_sz * 0.5,
            3.8,
            1.2,
            rgba_hex(
                if hov { STATUS_RED } else { TEXT_MUTED },
                if hov { 1.0 } else { 0.88 },
            ),
        );
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::PaneClose(pane_id),
        });
        right_edge -= 3.0;
    }

    // 2. 右分屏矢量图标
    right_edge -= btn_sz;
    {
        let r = [right_edge, btn_y, btn_sz, btn_sz];
        let hov = point_in_rect(hover_pos, r);
        let col = if hov { ACCENT_SPAWN } else { TEXT_MUTED };
        let alpha = if hov { 0.98 } else { 0.86 };
        if hov {
            layer.push_rounded_rect(
                r[0],
                r[1],
                r[2],
                r[3],
                5.0,
                rgba_hex(BG_HOVER, 0.8),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_rounded_rect(
            r[0] + 4.5,
            r[1] + 5.5,
            11.0,
            9.0,
            1.5,
            [0.0; 4],
            1.1,
            rgba_hex(col, alpha),
        );
        layer.push_rect(r[0] + 9.5, r[1] + 5.5, 1.0, 9.0, rgba_hex(col, alpha));
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::PaneSplitRight(pane_id),
        });
        right_edge -= 3.0;
    }

    // 3. 缩放矢量图标（Zoom 框）
    right_edge -= btn_sz;
    {
        let r = [right_edge, btn_y, btn_sz, btn_sz];
        let hov = point_in_rect(hover_pos, r);
        let col = if is_zoomed {
            ACCENT_NL
        } else if hov {
            TEXT_PRIMARY
        } else {
            TEXT_MUTED
        };
        let alpha = if hov || is_zoomed { 0.98 } else { 0.86 };
        if hov || is_zoomed {
            layer.push_rounded_rect(
                r[0],
                r[1],
                r[2],
                r[3],
                5.0,
                rgba_hex(BG_HOVER, 0.75),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_rounded_rect(
            r[0] + 5.0,
            r[1] + 5.0,
            10.0,
            10.0,
            1.5,
            [0.0; 4],
            1.15,
            rgba_hex(col, alpha),
        );
        if is_zoomed {
            layer.push_rounded_rect(
                r[0] + 7.5,
                r[1] + 7.5,
                5.0,
                5.0,
                1.0,
                rgba_hex(col, 0.9),
                0.0,
                [0.0; 4],
            );
        }
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::PaneZoom(pane_id),
        });
    }

    right_edge -= btn_sz + 3.;
    let rect = [right_edge, btn_y, btn_sz, btn_sz];
    let hover = point_in_rect(hover_pos, rect);
    let color = if floating {
        ACCENT_PRIMARY
    } else if hover {
        TEXT_PRIMARY
    } else {
        TEXT_MUTED
    };
    if hover {
        layer.push_rounded_rect(
            right_edge,
            btn_y,
            btn_sz,
            btn_sz,
            5.,
            rgba_hex(BG_HOVER, 0.8),
            0.,
            [0.; 4],
        );
    }
    for (idx, (dx, dy)) in [(4., 8.), (8., 4.)].into_iter().enumerate() {
        layer.push_rounded_rect(
            right_edge + dx,
            btn_y + dy,
            9.,
            8.,
            1.5,
            if idx == 1 {
                rgba_hex(if hover { BG_HOVER } else { BG_L1_FOCUSED }, 1.)
            } else {
                [0.; 4]
            },
            1.,
            rgba_hex(color, if hover || floating { 1. } else { 0.86 }),
        );
    }
    hits.push(HitRegion {
        rect,
        target: HitTarget::PaneFloat(pane_id),
    });
    right_edge - 8.
}
