use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_overlays(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    telemetry: &TelemetrySnapshot,
    ui: &UiState,

    w: f32,
    hits: &mut Vec<HitRegion>,
) {

    if ui.agent_menu_open {
        let items = &ui.agent_choices;
        let mw = (w - 32.).clamp(240., 348.);
        let row_h = 36.;
        let top_seg_h = 80.;
        let visible = items.len().min(((ui.height - 144.) / row_h).clamp(1., 9.) as usize);
        let start = ui.agent_index.saturating_sub(visible / 2).min(items.len() - visible);
        let mh = top_seg_h + visible as f32 * row_h + 12. + crate::ui::menu::FOOTER;
        let mx = ((w - mw) * 0.5).round();
        let my = ((ui.height - mh) * 0.5 + ui.menu_motion.rise).round();
        let layer = draw.add_layer(None);
        layer.push_rect(0.,0.,w,ui.height,rgba_hex(0,0.38));
        layer.push_shadow(mx, my, mw, mh, 10.0, 12.0, rgba_hex(0x000000, 0.5));
        layer.push_rounded_rect(
            mx,
            my,
            mw,
            mh,
            10.0,
            rgba_hex(BG_L2, 1.),
            1.0,
            rgba_hex(BORDER_STRONG, 1.0),
        );
        hits.push(HitRegion {
            rect: [mx, my, mw, mh],
            target: HitTarget::AgentMenuOverlay,
        });

        layer.push_text(atlas,"新建面板",mx+16.,my+12.,14.,TEXT_PRIMARY,1.,false,true,None);
        let track_r = [mx + 8.0, my + 42.0, mw - 16.0, 28.0];
        layer.push_rounded_rect(
            track_r[0],
            track_r[1],
            track_r[2],
            track_r[3],
            7.0,
            rgba_hex(BG_L1, 1.0),
            0.0,
            [0.0; 4],
        );
        let modes = AgentLaunchPlacement::MODES;
        let seg_pad = 3.0;
        let n = modes.len() as f32;
        let seg_w = (track_r[2] - seg_pad * 2.0 - (n - 1.0) * 2.0) / n;
        for (i, m) in modes.iter().enumerate() {
            let sr = [
                track_r[0] + seg_pad + i as f32 * (seg_w + 2.0),
                track_r[1] + seg_pad,
                seg_w,
                track_r[3] - seg_pad * 2.0,
            ];
            let active = ui.agent_placement == *m;
            let hov = point_in_rect(ui.hover_pos, sr);
            if hov && !active {
                layer.push_rounded_rect(
                    sr[0],
                    sr[1],
                    sr[2],
                    sr[3],
                    5.0,
                    rgba_hex(BG_L2, 1.0),
                    0.0,
                    [0.0; 4],
                );
            }
            if active {
                let left = track_r[0]+seg_pad+ui.menu_motion.column(i)*(seg_w+2.);
                layer.push_rounded_rect(left,sr[1],sr[2],sr[3],5.,rgba_hex(BG_HOVER,1.),0.,[0.;4]);
            }
            let lw = atlas.measure_text_width_bold(m.label(), 11.0, false, active);
            layer.push_text(
                atlas,
                m.label(),
                sr[0] + (sr[2] - lw) * 0.5,
                text_y_centered(sr[1], sr[3], 11.0),
                11.0,
                if active { TEXT_PRIMARY } else { TEXT_MUTED },
                1.0,
                false,
                active,
                None,
            );
            hits.push(HitRegion {
                rect: sr,
                target: HitTarget::AgentPlacementMode(*m),
            });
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
                layer.push_rounded_rect(
                    rr[0],
                    rr[1] + if selected {ui.menu_motion.offset(ui.agent_index,i,visible,row_h)} else {0.},
                    rr[2],
                    rr[3],
                    6.0,
                    if selected { rgba_hex(ACCENT_PRIMARY, 0.14) } else { rgba_hex(BG_HOVER, 1.0) },
                    0.0,
                    [0.0; 4],
                );
            }
            let icon_x=mx+18.;
            if !ui.ascii_icons {
                if *ag==AgentKind::Shell {
                    layer.push_text(atlas,">_",icon_x,text_y_centered(ry,rr[3],13.),13.,
                        TEXT_SECONDARY,1.,true,true,None);
                } else if !draw_agent_mark(layer,atlas,*ag,false,[icon_x,ry+rr[3]*0.5],16.,1.) {
                    layer.push_text(atlas,"◇",icon_x,text_y_centered(ry,rr[3],15.),15.,
                        TEXT_SECONDARY,1.,false,false,None);
                }
            }
            let tx=icon_x+if ui.ascii_icons {0.}else{28.};
            let name=if *ag==AgentKind::Claude {"Claude Code"}else{friendly_agent_name(*ag)};
            let right_note = if *ag == AgentKind::Shell && ui.agent_placement == AgentLaunchPlacement::Current {
                "复用或堆叠".to_string()
            } else if let Some(q) = telemetry.quotas.get(ag) {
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
        let lines = [
            ("Alt+Space", if ui.model_available {"指令栏与终端切换，Esc 保留草稿"} else {"打开模型设置"}),
            ("Alt+h/j/k/l", "聚焦左、下、上、右面板"),
            ("Alt+Shift+h/j/k/l", "与相邻格换位，保持当前布局"),
            ("Alt+P / 1–9", "面板列表 / 按当前工程面板编号跳转"),
            ("列表 · r / f / h", "重命名 / 分支 / 交接给其他 Agent"),
            ("F2 / Alt+Shift+F", "重命名当前面板 / 创建分支"),
            ("Alt+A / T", "新建面板 / 新建堆叠，h/l 选位置"),
            ("Alt+[ / ]", "上一层 / 下一层"),
            ("Alt+, / . / 0", "上一布局 / 下一布局 / 恢复递进分屏"),
            ("Alt+Z", "放大当前面板或还原"),
            ("Alt+U / Alt+Shift+U", "撤销 / 重做布局"),
            ("Alt+W / Alt+Shift+W", "工程列表，r 改名 / 收起当前工程"),
            ("Alt+E / G", "文件树 / Git 改动"),
            ("Alt+R / Alt+Shift+R", "运行中心 / 运行默认配置"),
            ("Alt+B / Q", "切换侧栏 / 刷新 Agent 额度"),
            ("Alt+N / Alt+Shift+N", "通知中心 / 跳到未读面板"),
            ("Alt+M", "锁定或解锁当前面板，锁定时按键直通"),
            ("Ctrl+Shift+N / W", "新建终端 / 关闭当前面板"),
            ("Ctrl+Shift+D / E", "向右分屏 / 向下分屏"),
            ("Ctrl+Shift+C / V", "复制 / 粘贴"),
            ("Ctrl+, / = / - / 0", "设置 / 放大字号 / 缩小字号 / 还原"),
            ("Alt+Shift+D", "窗口转后台，保留全部任务"),
            ("Ctrl+Shift+Q × 2", "三秒内按两次，结束整个会话"),
        ];
        let row_h = ((ui.height - hy - 60.) / lines.len() as f32).clamp(18., 23.);
        let hh = 52.0 + lines.len() as f32 * row_h;
        let layer = draw.add_layer(None);
        layer.push_shadow(hx, hy, hw, hh, 10.0, 14.0, rgba_hex(0x000000, 0.55));
        layer.push_rounded_rect(
            hx,
            hy,
            hw,
            hh,
            10.0,
            rgba_hex(BG_L2, 1.),
            1.0,
            rgba_hex(BORDER_STRONG, 1.0),
        );
        hits.push(HitRegion {
            rect: [hx, hy, hw, hh],
            target: HitTarget::HelpOverlay,
        });
        layer.push_text(
            atlas,
            "快捷键速查",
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
                rgba_hex(BG_L2, 1.0),
                0.0,
                [0.0; 4],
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
