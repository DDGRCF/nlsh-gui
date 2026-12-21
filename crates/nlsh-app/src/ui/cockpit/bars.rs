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
    layer.push_rect(0.0, 0.0, w, TOP_BAR_H, rgba_hex(BG_L0, 1.0));
    layer.push_rect(0.0, TOP_BAR_H - 1.0, w, 1.0, rgba_hex(BORDER_SUBTLE, 0.55));

    let mut rx=crate::ui::chrome::draw(layer,atlas,ui,w);
    if ui.model_loading && w > 560. {
        let label = "AI 加载中";
        rx -= atlas.measure_text_width(label, 11., false) + 10.;
        layer.push_text(atlas,label,rx,text_y_centered(0.,TOP_BAR_H,11.),11.,TEXT_SECONDARY,1.,false,false,None);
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
            rgba_hex(if ui.help_overlay_open { BG_L2 } else { BG_HOVER }, 1.0),
            0.0,
            [0.0; 4],
        );
    }
    let qw = atlas.measure_text_width_bold("?", 12.0, false, true);
    layer.push_text(
        atlas,
        "?",
        help_r[0] + (help_r[2] - qw) * 0.5,
        text_y_centered(btn_y, btn_h, 12.0),
        12.0,
        if ui.help_overlay_open {
            ACCENT_SPAWN
        } else if help_hov {
            TEXT_PRIMARY
        } else {
            TEXT_MUTED
        },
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
    if w >= 455. {
        rx -= 42.;
        let rect = [rx, btn_y, 42., btn_h];
        let color = if point_in_rect(ui.hover_pos, rect) { TEXT_PRIMARY } else { TEXT_MUTED };
        layer.push_text(atlas, "设置", rx+8., text_y_centered(btn_y,btn_h,11.5),11.5,color,1.,false,false,None);
        hits.push(HitRegion {rect, target: HitTarget::Settings});
    }
    let unread = ui.notices.count();
    let label = if unread > 0 { format!("通知 {unread}") }
        else if ui.notices.muted { "免打扰".into() } else { "通知".into() };
    let width = atlas.measure_text_width(&label, 11.5, false) + 16.;
    rx -= width;
    let rect = [rx, btn_y, width, btn_h];
    let tint = if unread > 0 { ACCENT_BASH } else if point_in_rect(ui.hover_pos, rect) {
        TEXT_PRIMARY
    } else { TEXT_MUTED };
    layer.push_text(atlas, &label, rx + 8., text_y_centered(btn_y, btn_h, 11.5),
        11.5, tint, 1., false, false, None);
    hits.push(HitRegion { rect, target: HitTarget::NoticeToggle });

    let locked = ui.locked_panes.contains(&layout.focused);
    for (text, target, active) in [
        (if locked { "解锁" } else { "锁键" }, HitTarget::ShortcutLock, locked),
        ("+", HitTarget::AgentMenuBtn, ui.agent_menu_open),
    ] {
        let plus = matches!(target, HitTarget::AgentMenuBtn);
        if !plus && rx < 150. {continue;}
        let width = if plus { 28. } else { atlas.measure_text_width(text, 11.5, false) + 16. };
        if rx < width + 48. { continue; }
        rx -= width + 3.;
        let rect = [rx, btn_y, width, btn_h];
        let hover = point_in_rect(ui.hover_pos, rect);
        let color = if active { ACCENT_BASH } else if hover { TEXT_PRIMARY } else { TEXT_SECONDARY };
        if hover || active {
            layer.push_rounded_rect(rx,btn_y,width,btn_h,6.,rgba_hex(color,0.12),0.,[0.;4]);
        }
        if plus {
            let (cx, cy) = (rx + width * 0.5, btn_y + btn_h * 0.5);
            for (w,h) in [(12., 1.6), (1.6, 12.)] {
                layer.push_rounded_rect(cx-w/2.,cy-h/2.,w,h,0.8,rgba_hex(color,1.),0.,[0.;4]);
            }
        } else {
            layer.push_text(atlas,text,rx+8.,text_y_centered(btn_y,btn_h,11.5),11.5,color,1.,false,false,None);
        }
        hits.push(HitRegion {rect,target});
    }

    layout_history::buttons(layer, atlas, layout, ui, hits, &mut rx);

    // 左侧：侧边栏折叠/展开按钮 + 极简面板页签（无框、去上下文与冗余摘要）
    let sb_btn = [10.0, btn_y, 24.0, btn_h];
    let sb_hov = point_in_rect(ui.hover_pos, sb_btn);
    if sb_hov || ui.sidebar_expanded {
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
    if ui.sidebar_expanded {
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
    if rx > 200. {
        let mut project = ui.projects.current.clone();
        while atlas.measure_text_width_bold(&project, 11.5, false, true) > 106. { project.pop(); }
        if project != ui.projects.current { project.push('…'); }
        let label = format!("{project}  ▾");
        let pw = atlas.measure_text_width_bold(&label, 11.5, false, true) + 20.;
        let rect = [lx, btn_y, pw, btn_h];
        layer.push_rounded_rect(lx, btn_y, pw, btn_h, 6., rgba_hex(ACCENT_PRIMARY,
            if point_in_rect(ui.hover_pos, rect) { 0.21 } else { 0.10 }), 0., [0.;4]);
        layer.push_text(atlas, &label, lx + 10., text_y_centered(btn_y, btn_h, 11.5),
            11.5, ACCENT_PRIMARY, 1., false, true, None);
        hits.push(HitRegion { rect, target: HitTarget::Projects });
        lx += pw + 8.;
    }
    let cwd = ui.explorer.directory.as_deref()
        .or_else(|| registry.get(layout.focused).map(|rec|rec.cwd.as_str()));
    if cwd.is_some_and(|cwd|ui.runs.matches(cwd, &ui.projects.current)) {
        crate::ui::controller::runner::toolbar(layer, atlas, ui, layout, hits, &mut lx, rx);
    }
    let max_lx = rx - 42.;
    if let Some(id) = layout.zoomed {
        let label = "还原布局";
        let width = atlas.measure_text_width(label, 11.5, false) + 16.;
        if lx + width <= max_lx {
            let rect = [lx, btn_y, width, btn_h];
            let color = if point_in_rect(ui.hover_pos, rect) { TEXT_PRIMARY } else { TEXT_MUTED };
            layer.push_text(atlas, label, lx + 8., text_y_centered(btn_y, btn_h, 11.5),
                11.5, color, 1., false, false, None);
            hits.push(HitRegion { rect, target: HitTarget::PaneZoom(id) });
            lx += width + 8.;
        }
        // A zoomed stack keeps its own rows. The workspace's other panes
        // remain accessible from the toolbar instead of displacing a row.
        if snap.stack_bars.iter().any(|s| s.panes.contains(&id) && s.panes.len() < snap.all_rects.len()) {
            zoom_tabs::render(layer, atlas, ui, registry, zoom_tabs::global_ids(snap),
                id, [lx, 0., max_lx - lx, TOP_BAR_H], 1., hits);
        }
        return;
    }
    if let Some(&first) = layout.hidden.last() {
        let label = format!("后台 {}", layout.hidden.len());
        let width = atlas.measure_text_width(&label, 11.5, false) + 16.;
        if lx + width <= max_lx {
            let rect = [lx, btn_y, width, btn_h];
            let color = if point_in_rect(ui.hover_pos, rect) { TEXT_PRIMARY } else { TEXT_MUTED };
            layer.push_text(atlas, &label, lx+8., text_y_centered(btn_y, btn_h, 11.5),
                11.5, color, 1., false, false, None);
            hits.push(HitRegion { rect, target: HitTarget::PaneList(first) });
            lx += width + 4.;
        }
    }
    for rec in registry.sorted_top(32, layout.focused).into_iter()
        .filter(|r| !layout.hidden.contains(&r.id)).take(6) {
        let is_focus = rec.id == layout.focused;
        let label = friendly_agent_name(rec.agent);
        let badge_w = badge_width(rec.id);
        let tw = if agent_mark(rec.agent,ui.ascii_icons).is_some() {14.} else {atlas.measure_text_width_bold(label, 11.5, false, is_focus)};
        let pw = (tw + badge_w + 29.0).min(170.0);
        if lx + pw > max_lx {
            break;
        }
        let r = [lx, btn_y, pw, btn_h];
        let hov = point_in_rect(ui.hover_pos, r);
        if is_focus || hov {
            layer.push_rounded_rect(
                r[0],
                r[1],
                r[2],
                r[3],
                6.0,
                rgba_hex(if is_focus { BG_L2 } else { BG_HOVER }, if is_focus { 1.0 } else { 0.55 }),
                0.0,
                [0.0; 4],
            );
        }
        if is_focus {
            let line_w = (r[2] - 18.0).max(10.0);
            layer.push_rounded_rect(
                r[0] + (r[2] - line_w) * 0.5,
                r[1] + r[3] - 2.0,
                line_w,
                1.5,
                0.75,
                rgba_hex(agent_color(rec.agent), 0.95),
                0.0,
                [0.0; 4],
            );
        }
        if ui.notices.unread(rec.id) {
            layer.push_rounded_rect(r[0] + 4.5, btn_y + (btn_h - 10.) * 0.5, 10., 10., 5.,
                rgba_hex(ACCENT_BASH, 0.2), 1., rgba_hex(ACCENT_BASH, 1.));
        }
        let dot_col = if rec.activity != AgentActivity::Idle {
            rgba_hex(activity_color(rec.activity), 0.95)
        } else {
            rgba_hex(TEXT_MUTED, 0.45)
        };
        layer.push_rounded_rect(
            r[0] + 7.0,
            btn_y + (btn_h - 5.0) * 0.5,
            5.0,
            5.0,
            2.5,
            dot_col,
            0.0,
            [0.0; 4],
        );
        pane_badge(
            layer, atlas, rec.id, [r[0] + 16.0, btn_y + btn_h * 0.5],
            focus_edge_color(rec.agent), is_focus, 1.0,
        );
        if !draw_agent_mark(layer,atlas,rec.agent,ui.ascii_icons,[r[0]+21.+badge_w,btn_y+btn_h*0.5],14.,1.) {
            layer.push_text(
                atlas,
                label,
                r[0] + 21.0 + badge_w,
                text_y_centered(btn_y, btn_h, 11.5),
                11.5,
                if is_focus {
                    TEXT_PRIMARY
                } else if hov {
                    TEXT_SECONDARY
                } else {
                    TEXT_MUTED
                },
                1.0,
                false,
                is_focus,
                Some(pw - badge_w - 25.0),
            );
        }
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::TopPanePill(rec.id),
        });
        lx += pw + 4.0;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_pane_header_actions(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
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

    // 1. 关闭按钮 ×（默认完全透明无边框，悬停柔红）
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
        layer.push_text(
            atlas,
            "×",
            r[0] + 6.0,
            btn_y + 2.5,
            13.0,
            if hov { STATUS_RED } else { TEXT_MUTED },
            if hov { 1.0 } else { 0.72 },
            false,
            true,
            None,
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
        let alpha = if hov { 0.95 } else { 0.72 };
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
        let alpha = if hov || is_zoomed { 0.95 } else { 0.72 };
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
    let color = if floating { ACCENT_PRIMARY } else if hover { TEXT_PRIMARY } else { TEXT_MUTED };
    if hover {
        layer.push_rounded_rect(right_edge, btn_y, btn_sz, btn_sz, 5.,
            rgba_hex(BG_HOVER, 0.8), 0., [0.; 4]);
    }
    for (dx, dy) in [(4., 8.), (8., 4.)] {
        layer.push_rounded_rect(right_edge + dx, btn_y + dy, 9., 8., 1.5,
            rgba_hex(BG_L2, 1.), 1., rgba_hex(color, if hover || floating { 1. } else { 0.72 }));
    }
    hits.push(HitRegion { rect, target: HitTarget::PaneFloat(pane_id) });
    right_edge - 8.
}
