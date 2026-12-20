use super::*;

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
    layout: &LayoutTree,
    hits: &mut Vec<HitRegion>,
    lx: &mut f32,
    rx: f32,
) {
    let r = &ui.runs;
    if r.catalog.entries.is_empty() || rx - *lx < 62. {
        return;
    }
    let i = r.preferred();
    let live = r
        .job(i, &layout.all_panes())
        .is_some_and(|id| r.jobs[&id].code.is_none());
    let name = &r.catalog.entries[i].name;
    let width = if rx - *lx > 166. {
        (atlas.measure_text_width(name, 11.5, false) + 56.).min(154.)
    } else {
        54.
    };
    let x = *lx;
    let a = [x, 5., 26., 24.];
    let b = [x + 26., 5., width - 26., 24.];
    let hover = point_in_rect(ui.hover_pos, a) || point_in_rect(ui.hover_pos, b);
    layer.push_rounded_rect(
        x,
        5.,
        width,
        24.,
        6.,
        rgba_hex(ACCENT_SPAWN, if hover { 0.16 } else { 0.075 }),
        0.,
        [0.; 4],
    );
    if live {
        layer.push_rounded_rect(
            x + 9.,
            13.,
            8.,
            8.,
            4.,
            rgba_hex(ACCENT_SPAWN, 1.),
            0.,
            [0.; 4],
        );
    } else {
        play(layer, x + 9., 17., ACCENT_SPAWN);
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
    layout: &LayoutTree,
    hits: &mut Vec<HitRegion>,
) {
    use self::Action::*;
    let r = &ui.runs;
    let sharing = !r.targets.is_empty();
    let confirm = r.confirm.is_some();
    let n = if sharing {
        r.targets.len()
    } else {
        r.catalog.entries.len()
    };
    let cursor = if sharing { r.agent } else { r.cursor };
    use crate::ui::menu;
    let rows = if confirm {
        1
    } else {
        n.min(((ui.height - 188. - menu::FOOTER) / 36.).clamp(1., 9.) as usize)
    };
    let w = (ui.width - 32.).clamp(260., 540.);
    let show_message=sharing || confirm || !r.message.is_empty();
    let h = (if show_message {148.}else{122.}) + rows as f32 * 36. + menu::FOOTER;
    let x = ((ui.width - w) / 2.).round();
    let y = ((ui.height - h) / 2. + ui.menu_motion.rise).round();
    let layer = draw.add_layer(None);
    layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.34));
    layer.push_shadow(x, y, w, h, 13., 20., rgba_hex(0, 0.42));
    layer.push_rounded_rect(
        x,
        y,
        w,
        h,
        13.,
        rgba_hex(BG_L1, 1.),
        1.,
        rgba_hex(BORDER_STRONG, 1.),
    );
    hits.push(HitRegion {
        rect: [x, y, w, h],
        target: HitTarget::Run(Inside),
    });
    let heading = if sharing {
        "交给当前工程的 Agent"
    } else if confirm {
        "允许执行此工程的配置？"
    } else {
        "运行与任务"
    };
    play(layer, x + 21., y + 25., ACCENT_SPAWN);
    layer.push_text(
        atlas,
        heading,
        x + 41.,
        y + 15.,
        14.,
        TEXT_PRIMARY,
        1.,
        false,
        true,
        Some(w - 104.),
    );
    layer.push_text(
        atlas,
        "×",
        x + w - 45.,
        y + 17.,
        11.,
        TEXT_MUTED,
        1.,
        false,
        false,
        None,
    );
    hits.push(HitRegion {
        rect: [x + w - 57., y + 5., 52., 36.],
        target: HitTarget::Run(Cancel),
    });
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
    let ids = layout.all_panes();
    let start = (cursor + 1).saturating_sub(rows);
    for row in 0..rows {
        let i = start + row;
        let top = y + 68. + row as f32 * 36.;
        let rect = [x + 10., top, w - 20., 34.];
        let active = cursor == i;
        if active || point_in_rect(ui.hover_pos, rect) {
            layer.push_rounded_rect(
                rect[0],
                top + if active && !confirm {ui.menu_motion.offset(i,row,rows,36.)} else {0.},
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
        let (title, kind, tag, color) = if sharing {
            (r.targets[i].1.as_str(), "Agent", "", ACCENT_NL)
        } else {
            let entry = &r.catalog.entries[i];
            let (tag, color) = match r.job(i, &ids).and_then(|id| r.jobs.get(&id)) {
                Some(j) if j.stopping => (
                    if j.code.is_some() {
                        "已停止"
                    } else {
                        "停止中"
                    },
                    TEXT_SECONDARY,
                ),
                Some(j) => match j.code {
                    Some(0) => ("已完成", ACCENT_SPAWN),
                    Some(_) => ("失败", STATUS_RED),
                    None => ("运行中", ACCENT_SPAWN),
                },
                None if r.recent.contains(&r.choice(i)) => ("最近使用", TEXT_SECONDARY),
                None if entry.default => ("默认构建", TEXT_SECONDARY),
                _ => (entry.file(), TEXT_MUTED),
            };
            (entry.name.as_str(), entry.kind, tag, color)
        };
        layer.push_text(
            atlas,
            kind,
            x + 21.,
            top + 9.,
            11.,
            if kind == "任务" {
                ACCENT_NL
            } else {
                ACCENT_SPAWN
            },
            1.,
            false,
            false,
            None,
        );
        layer.push_text(
            atlas,
            title,
            x + 72.,
            top + 8.,
            12.5,
            TEXT_PRIMARY,
            1.,
            false,
            active,
            Some(w - 190.),
        );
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
        "仅填入本地日志路径，检查后在 Agent 中回车发送"
    } else if confirm {
        "配置可执行任意命令。仅在信任来源时继续，本次会话记住授权。"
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
    let job = r.job(r.cursor, &ids).and_then(|id| r.jobs.get(&id));
    let running = job.is_some_and(|j| j.code.is_none());
    let bounds=[x,y+h,w];
    if running && !sharing && !confirm {
        menu::footer_with(layer,atlas,ui,hits,bounds,&[("j/k","移动"),("Enter","定位")]);
    } else {
        menu::footer(layer,atlas,ui,hits,bounds);
    }
    let primary = if sharing {
        "填入路径"
    } else if confirm {
        "允许并运行"
    } else if running {
        "定位"
    } else {
        "运行"
    };
    let mut actions = vec![(primary, Start, ACCENT_SPAWN)];
    if !sharing {
        actions.push(("编辑", Edit, TEXT_SECONDARY));
        if !confirm && job.is_some() {
            actions.push(("交给 Agent", Share, ACCENT_NL));
            if running {
                actions.push((
                    if job.unwrap().stopping {
                        "强停"
                    } else {
                        "停止"
                    },
                    Stop,
                    STATUS_RED,
                ));
                actions.push(("重启", Restart, TEXT_SECONDARY));
            }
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
        layer.push_rounded_rect(
            edge,
            bottom - 37.,
            bw,
            28.,
            6.,
            rgba_hex(color, if hover { 0.21 } else { 0.09 }),
            0.,
            [0.; 4],
        );
        layer.push_text(
            atlas,
            label,
            edge + 11.,
            bottom - 31.,
            11.5,
            color,
            1.,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect,
            target: HitTarget::Run(a),
        });
        edge -= 6.;
    }
}
