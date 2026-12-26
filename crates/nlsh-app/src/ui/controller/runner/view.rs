use super::*;

impl Job {
    fn status(&self) -> (&'static str, u32) {
        match (self.stopping, self.code) {
            (true, None) => ("停止中", TEXT_SECONDARY),
            (true, Some(_)) => ("已停止", TEXT_SECONDARY),
            (false, None) => ("运行中", ACCENT_PRIMARY),
            (false, Some(0)) if self.warned => ("警告", STATUS_AMBER),
            (false, Some(0)) => ("成功", ACCENT_SPAWN),
            (false, Some(_)) => ("失败", STATUS_RED),
        }
    }
    pub(super) fn description(&self) -> String {
        let (label, _) = self.status();
        let label = crate::ui::i18n::tr(label);
        match self.code {
            Some(code) if crate::ui::i18n::is_en() => format!(
                "{label}    exit {code}    {:.2} s",
                self.elapsed.as_secs_f32()
            ),
            Some(code) => format!(
                "{label}    退出码 {code}    {:.2} s",
                self.elapsed.as_secs_f32()
            ),
            None => label.into(),
        }
    }
}
fn play(layer: &mut DrawLayer, x: f32, y: f32, color: u32) {
    for i in 0..10 {
        let h = (11. - i as f32).max(1.);
        layer.push_rect(
            x + i as f32,
            y - h / 2.,
            1.,
            h,
            rgba_hex(color, if i == 9 { 0.65 } else { 0.96 }),
        );
    }
}
pub fn toolbar(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    _layout: &LayoutTree,
    hits: &mut Vec<HitRegion>,
    lx: &mut f32,
    rx: f32,
) {
    let r = &ui.runs;
    if r.catalog.entries.is_empty() || rx - *lx < 62. {
        return;
    }
    let i = r.preferred();
    let job = r.job(i).and_then(|id| r.jobs.get(&id));
    let live = job.is_some_and(|j| j.code.is_none());
    let accent = job.map_or(ACCENT_SPAWN, |j| j.status().1);
    let name = &r.catalog.entries[i].name;
    let width = if rx - *lx > 166. {
        (atlas.measure_text_width(name, 11.5, false) + 56.).min(154.)
    } else {
        54.
    };
    let x = *lx;
    let a = [x, 5., 26., 24.];
    let b = [x + 26., 5., width - 26., 24.];
    let hover_a = point_in_rect(ui.hover_pos, a);
    let hover_b = point_in_rect(ui.hover_pos, b);
    let hover = hover_a || hover_b;
    layer.push_gradient_rect(
        x,
        5.,
        width,
        24.,
        6.,
        rgba_hex(accent, if hover { 0.22 } else { 0.12 }),
        rgba_hex(accent, if hover { 0.13 } else { 0.06 }),
        0.75,
        rgba_hex(accent, if hover { 0.45 } else { 0.26 }),
        0.04,
    );
    if hover_a {
        layer.push_rounded_rect(x + 1., 6., 24., 22., 5., rgba_hex(accent, 0.18), 0., [0.; 4]);
    } else if hover_b && width > 54. {
        layer.push_rounded_rect(x + 26., 6., width - 27., 22., 5., rgba_hex(accent, 0.14), 0., [0.; 4]);
    }
    if width > 54. {
        layer.push_rect(x + 25.5, 9., 1., 16., rgba_hex(accent, 0.22));
    }
    if live {
        layer.push_rounded_rect(x + 9., 13., 8., 8., 4., rgba_hex(accent, 1.), 0., [0.; 4]);
    } else {
        play(layer, x + 9., 17., accent);
    }
    if width > 54. {
        layer.push_text(
            atlas,
            name,
            x + 28.,
            text_y_centered(5., 24., 11.5),
            11.5,
            TEXT_PRIMARY,
            0.93,
            false,
            false,
            Some(width - 51.),
        );
    }
    layer.push_text(
        atlas,
        "▾",
        x + width - 16.,
        text_y_centered(5., 24., 12.),
        12.,
        TEXT_SECONDARY,
        1.,
        false,
        false,
        None,
    );
    for (rect, action) in [(a, Action::Start), (b, Action::Open)] {
        hits.push(HitRegion {
            rect,
            target: HitTarget::Run(action),
        });
    }
    *lx += width + 8.;
}

pub fn render(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    _layout: &LayoutTree,
    hits: &mut Vec<HitRegion>,
) {
    use self::Action::*;
    let r = &ui.runs;
    let sharing = !r.targets.is_empty();
    let confirm = r.confirm.is_some();
    let cursor = if sharing { r.agent } else { r.cursor };
    use crate::ui::menu;
    let expanded = !sharing && !confirm && (0..r.catalog.entries.len()).any(|i| r.job(i).is_some());
    let Geometry {
        x,
        y,
        w,
        h,
        rows,
        header,
        console,
    } = geometry(ui, expanded);
    let layer = draw.add_layer(None);
    let floating = ui.run_height() == 0.;
    let radius = if floating { 12. } else { PANE_RADIUS };
    if floating {
        layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.46));
        layer.push_drop_shadow(x, y, w, h, radius, 28., 12., rgba_hex(0, 0.56));
    }
    layer.push_gradient_rect(
        x,
        y,
        w,
        h,
        radius,
        rgba_hex(BG_L1_FOCUSED, 1.),
        rgba_hex(BG_L1, 1.),
        1.,
        rgba_hex(BORDER_STRONG, 0.9),
        0.06,
    );
    hits.push(HitRegion {
        rect: [x, y, w, h],
        target: HitTarget::Run(Inside),
    });
    if !sharing && !confirm && (ui.height >= 590. || r.docked) {
        let rect = [x + w - 92., y + 10., 46., 24.];
        let hover = point_in_rect(ui.hover_pos, rect);
        layer.push_rounded_rect(
            rect[0],
            rect[1],
            rect[2],
            rect[3],
            6.,
            rgba_hex(if hover { BG_HOVER } else { BG_L2 }, if hover { 1. } else { 0.8 }),
            0.75,
            rgba_hex(BORDER_SUBTLE, 0.9),
        );
        let label = if r.docked {
            crate::ui::i18n::t("浮窗", "Float")
        } else {
            crate::ui::i18n::t("停靠", "Dock")
        };
        let lw = atlas.measure_text_width(label, 11., false);
        layer.push_text(
            atlas,
            label,
            rect[0] + (rect[2] - lw) * 0.5,
            text_y_centered(rect[1], rect[3], 11.),
            11.,
            if hover { TEXT_PRIMARY } else { TEXT_SECONDARY },
            1.,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect,
            target: HitTarget::Run(Dock),
        });
    }
    let heading = if sharing {
        crate::ui::i18n::t("交给 Agent", "Send to Agent")
    } else if confirm {
        crate::ui::i18n::t("信任此工程配置？", "Trust project config?")
    } else {
        crate::ui::i18n::t("运行与任务", "Tasks")
    };

    layer.push_text(
        atlas,
        heading,
        x + 20.,
        y + 13.,
        13.5,
        TEXT_PRIMARY,
        1.,
        false,
        true,
        Some(w - 118.),
    );
    let close_r = [x + w - 38., y + 10., 24., 24.];
    let close_hov = point_in_rect(ui.hover_pos, close_r);
    if close_hov {
        layer.push_rounded_rect(close_r[0], close_r[1], close_r[2], close_r[3], 6., rgba_hex(STATUS_RED, 0.18), 0., [0.; 4]);
    }
    layer.push_cross(
        close_r[0] + close_r[2] * 0.5,
        close_r[1] + close_r[3] * 0.5,
        4.0,
        1.25,
        rgba_hex(if close_hov { STATUS_RED } else { TEXT_MUTED }, 0.92),
    );
    hits.push(HitRegion {
        rect: [x + w - 42., y + 6., 36., 32.],
        target: HitTarget::Run(Cancel),
    });
    if header >= 68. {
        layer.push_text(
            atlas,
            &r.catalog.root.to_string_lossy(),
            x + 20.,
            y + 42.,
            11.,
            TEXT_SECONDARY,
            1.,
            false,
            false,
            Some(w - 40.),
        );
    }
    let start = (cursor + 1).saturating_sub(rows);
    for row in 0..rows {
        let i = start + row;
        let top = y + header + row as f32 * 36.;
        let rect = [x + 10., top, w - 20., 34.];
        let active = cursor == i;
        if active || point_in_rect(ui.hover_pos, rect) {
            layer.push_rounded_rect(
                rect[0],
                top + if active && !confirm {
                    ui.menu_motion.offset(i, row, rows, 36.)
                } else {
                    0.
                },
                rect[2],
                34.,
                7.,
                rgba_hex(
                    if active { ACCENT_PRIMARY } else { BG_HOVER },
                    if active { 0.15 } else { 0.75 },
                ),
                0.,
                [0.; 4],
            );
        }
        let (title, tag, color) = if sharing {
            (r.targets[i].1.as_str(), "", ACCENT_NL)
        } else {
            let entry = &r.catalog.entries[i];
            let (tag, color) = match r.job(i).and_then(|id| r.jobs.get(&id)) {
                Some(_) if active && expanded => ("", TEXT_MUTED),
                Some(j) => j.status(),
                None if r.recent.contains(&r.choice(i)) => (crate::ui::i18n::t("最近", "Recent"), TEXT_SECONDARY),
                None if entry.default => (crate::ui::i18n::t("默认", "Default"), TEXT_SECONDARY),
                _ => ("", TEXT_MUTED),
            };
            (entry.name.as_str(), tag, color)
        };
        layer.push_text(
            atlas,
            title,
            x + 21.,
            top + 8.,
            12.5,
            TEXT_PRIMARY,
            1.,
            false,
            active,
            Some(w - 139.),
        );
        let tag = crate::ui::i18n::tr(tag);
        let tw = atlas.measure_text_width(tag, 11., false);
        layer.push_text(
            atlas,
            tag,
            x + w - tw - 22.,
            top + 9.,
            11.,
            color,
            1.,
            false,
            false,
            None,
        );
        if !confirm {
            hits.push(HitRegion {
                rect,
                target: HitTarget::Run(if active { Start } else { Select(i) }),
            });
        }
    }
    let bottom = y + h - menu::FOOTER;
    let hint = if !r.message.is_empty() {
        r.message.as_str()
    } else if sharing {
        crate::ui::i18n::t("仅填入日志路径，确认后发送", "Inserts log path only")
    } else if confirm {
        crate::ui::i18n::t("可执行任意命令，仅信任已知来源（本会话有效）", "Runs arbitrary commands. Only trust known sources.")
    } else {
        ""
    };
    layer.push_text(
        atlas,
        hint,
        x + 20.,
        bottom - 70.,
        11.5,
        if r.message.is_empty() {
            TEXT_SECONDARY
        } else {
            STATUS_AMBER
        },
        1.,
        false,
        false,
        Some(w - 40.),
    );
    layer.push_rect(
        x + 16.,
        bottom - 46.,
        w - 32.,
        1.,
        rgba_hex(BORDER_STRONG, 0.6),
    );
    let job = r.job(r.cursor).and_then(|id| r.jobs.get(&id));
    if expanded && job.is_none() {
        let [cx, cy, cw, ch] = console;
        layer.push_rounded_rect(
            cx,
            cy,
            cw,
            ch,
            8.,
            rgba_hex(BG_L0, 1.),
            1.,
            rgba_hex(BORDER_SUBTLE, 0.9),
        );
        let prompt = crate::ui::i18n::t("运行后显示输出", "Output appears here");
        let tw = atlas.measure_text_width(prompt, 12., false);
        layer.push_text(
            atlas,
            prompt,
            cx + (cw - tw) / 2.,
            text_y_centered(cy, ch, 12.),
            12.,
            TEXT_MUTED,
            1.,
            false,
            false,
            None,
        );
    } else if expanded {
        let [cx, cy, cw, ch] = console;
        let grid = &r.grid;
        let caption = if grid.display_offset > 0 {
            format!("↑ {} 行   End 回到底部", grid.display_offset)
        } else if r.input {
            "输入中".into()
        } else if job.is_some_and(|j| j.code.is_none()) {
            "Tab 输入".into()
        } else {
            String::new()
        };
        let job = job.unwrap();
        let summary = job.description();
        layer.push_text(
            atlas,
            &summary,
            cx + 4.,
            cy - 23.,
            11.5,
            job.status().1,
            1.,
            false,
            true,
            Some(cw - 10.),
        );
        let tw = atlas
            .measure_text_width(&caption, 11., false)
            .min((cw - atlas.measure_text_width(&summary, 11.5, false) - 20.).max(0.));
        layer.push_text(
            atlas,
            &caption,
            cx + cw - tw - 4.,
            cy - 23.,
            11.,
            TEXT_MUTED,
            1.,
            false,
            false,
            Some(tw),
        );
        layer.push_rounded_rect(
            cx,
            cy,
            cw,
            ch,
            8.,
            rgba_hex(BG_L0, 1.),
            1.,
            rgba_hex(
                if r.input {
                    ACCENT_PRIMARY
                } else {
                    BORDER_SUBTLE
                },
                if r.input { 0.72 } else { 0.9 },
            ),
        );
        let cols = ((cw - 20.) / atlas.mono_cell_w).floor() as u16;
        let rows = ((ch - 16.) / atlas.mono_line_h).floor() as u16;
        crate::ui::cockpit::terminal_cells(
            layer,
            atlas,
            grid,
            [cx + 10., cy + 8.],
            (cols, rows),
            None,
            1.,
            1.,
        );
        if r.input && grid.cursor_visible && grid.cursor_col < cols && grid.cursor_row < rows {
            let [x, y, width, height] = grid.cursor_rect(
                cx + 10. + grid.cursor_col as f32 * atlas.mono_cell_w,
                cy + 8. + grid.cursor_row as f32 * atlas.mono_line_h,
                atlas.mono_cell_w, atlas.mono_line_h,
            );
            layer.push_rect(x, y, width, height, rgba_hex(ACCENT_PRIMARY, 1.));
        }
        hits.push(HitRegion {
            rect: console,
            target: HitTarget::Run(Console),
        });
    }
    let running = job.is_some_and(|j| j.code.is_none());
    let bounds = [x, y + h, w];
    if r.input {
        menu::footer_with(layer, atlas, ui, hits, bounds, &[("Esc", "返回列表")]);
    } else if running && !sharing && !confirm {
        menu::footer_with(
            layer,
            atlas,
            ui,
            hits,
            bounds,
            &[("j/k", "移动"), ("Enter", "输入")],
        );
    } else {
        menu::footer(layer, atlas, ui, hits, bounds);
    }
    let primary = if sharing {
        crate::ui::i18n::t("填入路径", "Insert path")
    } else if confirm {
        crate::ui::i18n::t("允许并运行", "Trust & run")
    } else if running {
        crate::ui::i18n::t("输入", "Input")
    } else {
        crate::ui::i18n::t("运行", "Run")
    };
    let mut actions = vec![(primary, Start, ACCENT_SPAWN)];
    if !sharing && !confirm && job.is_some() {
        actions.push((crate::ui::i18n::t("交给 Agent", "Send"), Share, TEXT_SECONDARY));
        if running {
            actions.push((
                if job.unwrap().stopping {
                    crate::ui::i18n::t("强停", "Kill")
                } else {
                    crate::ui::i18n::t("停止", "Stop")
                },
                Stop,
                STATUS_RED,
            ));
            actions.push((crate::ui::i18n::t("重启", "Restart"), Restart, TEXT_SECONDARY));
        }
    }
    let mut edge = x + w - 14.;
    for (label, a, color) in actions {
        let bw = atlas.measure_text_width(label, 11.5, false) + 22.;
        if edge - bw < x + 6. {
            break;
        }
        edge -= bw;
        let rect = [edge, bottom - 37., bw, 28.];
        let hover = point_in_rect(ui.hover_pos, rect);
        let primary_btn = matches!(a, Start);
        layer.push_rounded_rect(
            edge,
            bottom - 37.,
            bw,
            28.,
            6.,
            if primary_btn {
                rgba_hex(color, if hover { 0.28 } else { 0.18 })
            } else {
                rgba_hex(if hover { BG_HOVER } else { BG_L2 }, if hover { 0.95 } else { 0.75 })
            },
            0.85,
            if primary_btn {
                rgba_hex(color, if hover { 0.7 } else { 0.45 })
            } else {
                rgba_hex(BORDER_SUBTLE, 0.95)
            },
        );
        layer.push_text(
            atlas,
            label,
            edge + 11.,
            text_y_centered(bottom - 37., 28., 11.5),
            11.5,
            if primary_btn || hover { color } else { TEXT_SECONDARY },
            1.,
            false,
            primary_btn,
            None,
        );
        hits.push(HitRegion {
            rect,
            target: HitTarget::Run(a),
        });
        edge -= 6.;
    }
}

pub(super) struct Geometry {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rows: usize,
    header: f32,
    pub(super) console: [f32; 4],
}
pub(super) fn geometry(ui: &UiState, expanded: bool) -> Geometry {
    let r = &ui.runs;
    let sharing = !r.targets.is_empty();
    let confirm = r.confirm.is_some();
    let n = if sharing {
        r.targets.len()
    } else {
        r.catalog.entries.len()
    };
    let pinned = ui.run_height();
    if pinned > 0. {
        let h = pinned - 2. * PANE_GAP;
        let w = ui.width - 2. * PANE_GAP;
        let y = ui.height - pinned + PANE_GAP;
        let rows = if expanded {
            n.min(1)
        } else {
            n.min(((h - 150.) / 36.).floor() as usize)
        };
        let top = y + 42. + 36. * rows as f32 + 36.;
        let bottom = y + h - crate::ui::menu::FOOTER - if r.message.is_empty() { 54. } else { 80. };
        return Geometry {
            x: PANE_GAP,
            y,
            w,
            h,
            rows,
            header: 42.,
            console: [PANE_GAP + 14., top, w - 28., (bottom - top).max(40.)],
        };
    }
    let short = expanded && ui.height < 410.;
    let header = if short { 42. } else { 68. };
    let base = header
        + crate::ui::menu::FOOTER
        + if sharing || confirm || !r.message.is_empty() {
            80.
        } else {
            54.
        };
    let reserve = if expanded {
        (ui.height * 0.36).clamp(92., 300.)
    } else {
        0.
    };
    let rows = if confirm {
        1
    } else {
        n.min(
            ((ui.height - base - reserve - 36.) / 36.).clamp(1., if expanded { 4. } else { 9. })
                as usize,
        )
    };
    let w = (ui.width - 32.).clamp(240., if expanded { 864. } else { 540. });
    let compact = base + 36. * rows as f32;
    let extra = if expanded {
        (ui.height - compact - if short { 16. } else { 40. }).clamp(84., 340.)
    } else {
        0.
    };
    let h = compact + extra;
    let x = ((ui.width - w) / 2.).round();
    let y = ((ui.height - h) / 2. + ui.menu_motion.rise).round();
    Geometry {
        x,
        y,
        w,
        h,
        rows,
        header,
        console: [
            x + 14.,
            y + header + 36. + 36. * rows as f32,
            w - 28.,
            extra - 40.,
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_console_leaves_space_for_terminal_output() {
        let mut ui = UiState::default();
        ui.width = 380.;
        ui.height = 318.;
        ui.runs
            .catalog
            .add(
                &serde_json::json!({"tasks":[{"label":"Build"}]}),
            )
            .unwrap();
        let bounds = geometry(&ui, true);
        assert!(bounds.console[3] >= 96.);
        assert!(bounds.h <= ui.height);
    }

    #[test]
    fn exit_status_takes_priority_over_text_and_manual_stop_wins() {
        let mut job = Job {
            root: PathBuf::new(),
            project: String::new(),
            key: String::new(),
            log: PathBuf::new(),
            started: Instant::now(),
            elapsed: Duration::ZERO,
            warned: false,
            eof: false,
            code: None,
            stopping: false,
            restart: None,
        };
        assert_eq!(job.status().0, "运行中");
        job.code = Some(0);
        assert_eq!(job.status().0, "成功");
        job.warned = true;
        assert_eq!(job.status().0, "警告");
        job.code = Some(7);
        assert_eq!(job.status().0, "失败");
        assert!(job.description().contains("退出码 7"));
        job.stopping = true;
        assert_eq!(job.status().0, "已停止");
    }
}
