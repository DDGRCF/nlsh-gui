use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_overlays(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    telemetry: &TelemetrySnapshot,
    ui: &UiState,

    w: f32,
    hits: &mut Vec<HitRegion>,
    ime: &mut [f32; 4],
) {

    if ui.agent_menu_open {
        let items = &ui.agent_choices;
        let mw = (w - 32.).clamp(240., 348.);
        let row_h = 36.;
        let top_seg_h = 80.;
        let capacity = (1 + AgentKind::all_agents().len()).min(((ui.height - 144.) / row_h).clamp(1., 9.) as usize);
        let visible = items.len().clamp(1, capacity);
        let start = ui.agent_index.saturating_sub(visible / 2).min(items.len().saturating_sub(visible));
        let mh = top_seg_h + visible as f32 * row_h + 12. + crate::ui::menu::FOOTER;
        let mx = ((w - mw) * 0.5).round();
        // Keep the search field stationary while the results shrink.
        let full_height = mh + (capacity - visible) as f32 * row_h;
        let my = ((ui.height - full_height) * 0.5 + ui.menu_motion.rise).round();
        let layer = draw.add_layer(None);
        layer.push_rect(0.,0.,w,ui.height,rgba_hex(0,0.48));
        layer.push_drop_shadow(mx, my, mw, mh, 12.0, 26.0, 12.0, rgba_hex(0x000000, 0.58));
        layer.push_gradient_rect(
            mx,
            my,
            mw,
            mh,
            12.0,
            rgba_hex(BG_L2, 1.),
            rgba_hex(BG_L1_FOCUSED, 1.),
            1.0,
            rgba_hex(BORDER_STRONG, 0.95),
            0.08,
        );
        hits.push(HitRegion {
            rect: [mx, my, mw, mh],
            target: HitTarget::AgentMenuOverlay,
        });

        let title = match ui.agent_placement {
            AgentLaunchPlacement::Auto => crate::ui::i18n::t("新建面板", "New Pane"),
            AgentLaunchPlacement::Stack => crate::ui::i18n::t("新建堆叠", "New Stack"),
            AgentLaunchPlacement::Floating => crate::ui::i18n::t("新建浮窗", "New Float"),
        };
        layer.push_text(atlas,title,mx+16.,my+12.,14.,TEXT_PRIMARY,1.,false,true,None);
        // 单焦点原则：搜索框退居柔和内凹底槽，把视觉焦点留给当前选中的列表项。
        layer.push_rounded_rect(mx+10.,my+39.,mw-20.,32.,7.,rgba_hex(BG_L0,1.),1.,rgba_hex(BORDER_SUBTLE,0.9));
        let mut text = ui.agent_query.clone();
        if let Some((pre,_)) = &ui.ime_preedit { text.push_str(pre); }
        while !text.is_empty() && atlas.measure_text_width(&text,13.,false) > mw-44. {
            text.remove(0);
        }
        let x = mx+20.;
        let y = my+46.;
        let cx = x+atlas.measure_text_width(&text,13.,false);
        layer.push_text(
            atlas,
            if text.is_empty() { crate::ui::i18n::t("搜索 Shell / Agent", "Search Shell / Agent") } else { &text },
            if text.is_empty() { x + 7. } else { x },
            y,
            13.,
            if text.is_empty(){TEXT_MUTED}else{TEXT_PRIMARY},
            1.,
            false,
            false,
            Some(mw-44.),
        );
        layer.push_rect(cx,y,1.5,17.,rgba_hex(ACCENT_PRIMARY,1.));
        *ime = [cx,y,1.5,17.];
        if items.is_empty() {
            layer.push_text(atlas, crate::ui::i18n::t("没有匹配项", "No matches"), x, my+top_seg_h+12., 12., TEXT_MUTED, 1., false, false, None);
        }
        layer.push_rect(
            mx + 10.0,
            my + top_seg_h - 1.0,
            mw - 20.0,
            1.0,
            rgba_hex(BORDER_SUBTLE, 0.7),
        );

        for (i, ag) in items.iter().skip(start).take(visible).enumerate() {
            let ry = my + top_seg_h + 4.0 + i as f32 * row_h;
            let rr = [mx + 6.0, ry, mw - 12.0, row_h - 2.0];
            let hov = point_in_rect(ui.hover_pos, rr);
            let selected = start + i == ui.agent_index;
            if hov || selected {
                let row_y = rr[1] + if selected {ui.menu_motion.offset(ui.agent_index,i,visible,row_h)} else {0.};
                layer.push_gradient_rect(
                    rr[0],
                    row_y,
                    rr[2],
                    rr[3],
                    7.0,
                    if selected { rgba_hex(ACCENT_PRIMARY, 0.2) } else { rgba_hex(BG_HOVER, 0.72) },
                    if selected { rgba_hex(ACCENT_PRIMARY, 0.11) } else { rgba_hex(BG_HOVER, 0.55) },
                    if selected { 1.0 } else { 0.0 },
                    if selected { rgba_hex(ACCENT_PRIMARY, 0.35) } else { [0.0; 4] },
                    if selected { 0.06 } else { 0.0 },
                );
                if selected {
                    layer.push_rounded_rect(rr[0] + 1.0, row_y + 7.0, 2.5, rr[3] - 14.0, 1.25, rgba_hex(ACCENT_PRIMARY, 0.95), 0.0, [0.0; 4]);
                }
            }
            let icon_x=mx+16.;
            let ag_tint = if *ag == AgentKind::Shell { ACCENT_PRIMARY } else { agent_color(*ag) };
            if !ui.ascii_icons {
                let plate = 24.0;
                layer.push_rounded_rect(
                    icon_x,
                    ry + (rr[3] - plate) * 0.5,
                    plate,
                    plate,
                    6.0,
                    rgba_hex(ag_tint, if selected { 0.2 } else { 0.11 }),
                    0.5,
                    rgba_hex(ag_tint, if selected { 0.32 } else { 0.18 }),
                );
                if !draw_agent_mark(layer,atlas,*ag,false,[icon_x+4.5,ry+rr[3]*0.5],15.,1.) {
                    layer.push_text(atlas,"◇",icon_x+6.0,text_y_centered(ry,rr[3],14.),14.,
                        ag_tint,1.,false,false,None);
                }
            }
            let tx=icon_x+if ui.ascii_icons {0.}else{34.};
            let name=if *ag==AgentKind::Claude {"Claude Code"}else{friendly_agent_name(*ag)};
            let right_note = if let Some(q) = telemetry.quotas.get(ag) {
                q.windows
                    .first()
                    .map(|win| format!("{} {}%", win.label, win.used_percent))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let nw=atlas.measure_text_width(&right_note,10.5,false).min((mw*0.34).floor());
            layer.push_text(atlas,name,tx,text_y_centered(ry,rr[3],12.5),12.5,
                TEXT_PRIMARY,1.,false,selected,Some(mx+mw-28.-nw-tx));
            if !right_note.is_empty() {
                layer.push_text(
                    atlas,
                    &right_note,
                    rr[0] + rr[2] - nw - 10.0,
                    text_y_centered(ry, rr[3], 10.5),
                    10.5,
                    TEXT_MUTED,
                    1.0,
                    false,
                    false,
                    Some(nw),
                );
            }
            hits.push(HitRegion {
                rect: rr,
                target: HitTarget::SpawnAgent(*ag),
            });
        }
        crate::ui::menu::footer(layer, atlas, ui, hits, [mx, my + mh, mw]);
    }

    // 快捷键速查浮层 (F1 / Alt+?)
    if ui.help_overlay_open {
        let hw = 472.0_f32.min(w - 28.0);
        let hx = (w - hw - 12.0).max(12.0);
        let hy = TOP_BAR_H + 8.0;
        let en = crate::ui::i18n::is_en();
        let lines = if en {
            [
                ("Alt+Space", if ui.model_available { "Dock / terminal (keeps draft)" } else { "Commands & shortcuts" }),
                ("Alt+h/j/k/l", "Focus pane"),
                ("Alt+Shift+h/j/k/l", "Swap pane"),
                ("Alt+P / 1–9", "Switch pane / jump by ID"),
                ("List · r / f / h", "Rename / Fork / Handoff"),
                ("F2 / Alt+Shift+F", "Rename / Fork pane"),
                ("Alt+A / T", "New pane / Stack"),
                ("Alt+[ / ]", "Prev / Next tab"),
                ("Alt+, / . / 0", "Prev / Next / Reset layout"),
                ("Alt+F / Alt+V", "Float pane / Toggle layer"),
                ("Alt+Z", "Zoom / Restore"),
                ("Alt+U / Alt+Shift+U", "Undo / Redo layout"),
                ("Alt+O", "SSH hosts / Local"),
                ("Alt+W / Alt+Shift+W", "Projects (r) / Hide project"),
                ("Alt+E / G", "Files / Git changes"),
                ("Alt+R / Alt+Shift+R", "Tasks / Run default"),
                ("Alt+B / Q", "Sidebar / Refresh quotas"),
                ("Alt+N / Alt+Shift+N", "Task board / Next unread"),
                ("Alt+M", "Lock pane keys"),
                ("Ctrl+Shift+N / W", "New shell / Close pane"),
                ("Ctrl+Shift+D / E", "Split right / down"),
                ("Ctrl+Shift+C / V", "Copy / Paste"),
                ("Ctrl+, / = / - / 0", "Settings / Font + − 0"),
                ("Alt+Shift+D", "Detach (keep tasks)"),
                ("Ctrl+Shift+Q × 2", "Quit session (×2 in 3s)"),
            ]
        } else {
            [
                ("Alt+Space", if ui.model_available { "指令栏 / 终端（保留草稿）" } else { "搜索命令与快捷键" }),
                ("Alt+h/j/k/l", "聚焦相邻面板"),
                ("Alt+Shift+h/j/k/l", "与相邻格换位"),
                ("Alt+P / 1–9", "面板列表 / 按编号跳转"),
                ("列表 · r / f / h", "重命名 / 分支 / 交接"),
                ("F2 / Alt+Shift+F", "重命名 / 创建分支"),
                ("Alt+A / T", "新建面板 / 堆叠"),
                ("Alt+[ / ]", "上一页签 / 下一页签"),
                ("Alt+, / . / 0", "切换 / 恢复布局"),
                ("Alt+F / Alt+V", "悬浮 / 显隐悬浮层"),
                ("Alt+Z", "放大或还原"),
                ("Alt+U / Alt+Shift+U", "撤销 / 重做布局"),
                ("Alt+O", "远程主机 / 本地"),
                ("Alt+W / Alt+Shift+W", "工程（r 改名）/ 收起"),
                ("Alt+E / G", "文件树 / Git 改动"),
                ("Alt+R / Alt+Shift+R", "运行中心 / 默认任务"),
                ("Alt+B / Q", "侧栏 / 刷新额度"),
                ("Alt+N / Alt+Shift+N", "任务看板 / 未读面板"),
                ("Alt+M", "锁定按键直通"),
                ("Ctrl+Shift+N / W", "新建终端 / 关闭面板"),
                ("Ctrl+Shift+D / E", "右分屏 / 下分屏"),
                ("Ctrl+Shift+C / V", "复制 / 粘贴"),
                ("Ctrl+, / = / - / 0", "设置 / 字号 + − 0"),
                ("Alt+Shift+D", "转后台（保留任务）"),
                ("Ctrl+Shift+Q × 2", "结束会话（3 秒两次）"),
            ]
        };
        let row_h = ((ui.height - hy - 60.) / lines.len() as f32).clamp(18., 23.);
        let hh = 52.0 + lines.len() as f32 * row_h;
        let layer = draw.add_layer(None);
        layer.push_drop_shadow(hx, hy, hw, hh, 12.0, 26.0, 12.0, rgba_hex(0x000000, 0.58));
        layer.push_gradient_rect(
            hx,
            hy,
            hw,
            hh,
            12.0,
            rgba_hex(BG_L2, 0.99),
            rgba_hex(BG_L1_FOCUSED, 0.99),
            1.0,
            rgba_hex(BORDER_STRONG, 0.95),
            0.08,
        );
        hits.push(HitRegion {
            rect: [hx, hy, hw, hh],
            target: HitTarget::HelpOverlay,
        });
        layer.push_text(
            atlas,
            crate::ui::i18n::t("快捷键", "Shortcuts"),
            hx + 16.0,
            hy + 12.0,
            12.5,
            TEXT_PRIMARY,
            1.0,
            false,
            true,
            None,
        );
        let esc_r = [hx + hw - 50.0, hy + 9.0, 38.0, 22.0];
        let esc_hov = point_in_rect(ui.hover_pos, esc_r);
        if esc_hov {
            layer.push_rounded_rect(
                esc_r[0],
                esc_r[1],
                esc_r[2],
                esc_r[3],
                5.0,
                rgba_hex(BG_HOVER, 1.0),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_text(
            atlas,
            "Esc",
            esc_r[0] + 9.0,
            text_y_centered(esc_r[1], esc_r[3], 11.0),
            11.0,
            if esc_hov { TEXT_PRIMARY } else { TEXT_MUTED },
            1.0,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect: esc_r,
            target: HitTarget::HelpToggle,
        });
        layer.push_rect(hx + 14.0, hy + 38.0, hw - 28.0, 1.0, rgba_hex(BORDER_SUBTLE, 0.75));

        let mut ly = hy + 46.0;
        for (key_s, desc) in lines {
            let kw = atlas.measure_text_width(key_s, 10.5, true) + 12.0;
            layer.push_rounded_rect(
                hx + 16.0,
                ly - 1.5,
                kw,
                18.0,
                4.0,
                rgba_hex(BG_L3, 0.85),
                0.75,
                rgba_hex(BORDER_SUBTLE, 0.9),
            );
            layer.push_text(atlas, key_s, hx + 22.0, ly + 1.0, 10.5, TEXT_PRIMARY, 1.0, true, false, None);
            layer.push_text(
                atlas,
                desc,
                hx + 154.0,
                ly + 1.0,
                11.0,
                TEXT_SECONDARY,
                1.0,
                false,
                false,
                Some(hw - 168.0),
            );
            ly += row_h;
        }
    }
}
