use super::cockpit::{point_in_rect, text_y_centered, HitRegion, HitTarget, UiState};
use crate::render::{theme::*, DrawList, GlyphAtlas};

#[derive(Clone, Copy, Debug)]
pub enum ProjectAction {
    New,
    Save,
    Move(nlsh_core::PaneId),
}
#[derive(Clone, Debug)]
pub struct Editor {
    pub action: Option<ProjectAction>,
    pub id: Option<nlsh_core::PaneId>,
    pub original: String,
    pub text: String,
    pub replace: bool,
    pub error: String,
    pub handoff: Option<Handoff>,
}
impl Editor {
    pub fn new(id: Option<nlsh_core::PaneId>, text: String) -> Self {
        Self {
            action: None,
            id,
            original: text.clone(),
            text,
            replace: true,
            error: String::new(),
            handoff: None,
        }
    }
    pub fn input(&mut self, s: &str) {
        if self.replace {
            self.text.clear();
            self.replace = false;
        }
        self.error.clear();
        let limit = if let Some(h) = self.handoff.as_mut() {
            h.scroll = 0;
            if self.text.chars().count() + s.chars().count() > 640 {
                self.error = "交接说明超过 640 字，请精简后再粘贴".into();
                return;
            }
            640usize
        } else {
            128
        };
        self.text.extend(
            s.chars()
                .filter(|c| !c.is_control())
                .take(limit.saturating_sub(self.text.chars().count())),
        );
    }
}
#[derive(Clone, Debug)]
pub struct ProjectMenu {
    pub editor: Option<Editor>,
    pub current: String,
    pub selected: Option<usize>,
    pub entries: Vec<(String, usize, bool)>,
    pub destinations: std::collections::BTreeMap<usize,String>,
}
impl Default for ProjectMenu {
    fn default() -> Self {
        Self {
            editor: None,
            current: "桌面".into(),
            selected: None,
            entries: Vec::new(),
            destinations: Default::default(),
        }
    }
}
pub(super) fn render(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    ime: &mut [f32; 4],
) {
    let m = &ui.projects;
    if let Some(e) = &m.editor {
        if let Some(h) = &e.handoff {
            render_handoff(draw, atlas, ui, e, h, ime, hits);
            return;
        }
        let w = (ui.width - 32.).clamp(248., 440.);
        let x = (ui.width - w) * 0.5;
        let height = if e.error.is_empty() && e.id.is_none() {
            100.
        } else {
            136.
        } + super::menu::FOOTER;
        let y = ((ui.height - height) * 0.38).max(0.);
        let layer = draw.add_layer(None);
        layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.46));
        layer.push_drop_shadow(x, y, w, height, 12., 26., 12., rgba_hex(0, 0.56));
        layer.push_gradient_rect(
            x,
            y,
            w,
            height,
            12.,
            rgba_hex(BG_L2, 1.),
            rgba_hex(BG_L1_FOCUSED, 1.),
            1.,
            rgba_hex(BORDER_STRONG, 0.95),
            0.08,
        );
        let title = match e.action {
            Some(ProjectAction::New) => super::i18n::t("新建工程", "New Project"),
            Some(ProjectAction::Save) => super::i18n::t("保存为工程", "Save as Project"),
            Some(ProjectAction::Move(_)) => super::i18n::t("移入工程", "Move to Project"),
            None if e.id.is_some() => super::i18n::t("面板标题", "Pane Title"),
            None => super::i18n::t("重命名工程", "Rename Project"),
        };
        layer.push_text(
            atlas,
            title,
            x + 18.,
            y + 16.,
            14.,
            TEXT_PRIMARY,
            1.,
            false,
            true,
            None,
        );
        layer.push_rounded_rect(
            x + 16.,
            y + 44.,
            w - 32.,
            38.,
            6.,
            rgba_hex(
                if e.replace { ACCENT_PRIMARY } else { BG_L0 },
                if e.replace { 0.18 } else { 1. },
            ),
            1.,
            rgba_hex(ACCENT_PRIMARY, 0.7),
        );
        let mut text = format!(
            "{}{}",
            e.text,
            ui.ime_preedit.as_ref().map(|v| v.0.as_str()).unwrap_or("")
        );
        if !e.replace {
            text.push('│');
        }
        while !text.is_empty() && atlas.measure_text_width(&text, 14., false) > w - 54. {
            text.remove(0);
        }
        *ime = [
            x + 26. + atlas.measure_text_width(text.trim_end_matches('│'), 14., false),
            y + 54.,
            2.,
            19.,
        ];
        layer.push_text(
            atlas,
            &text,
            x + 26.,
            y + 54.,
            14.,
            TEXT_PRIMARY,
            1.,
            false,
            false,
            None,
        );
        let hint = if !e.error.is_empty() {
            &e.error
        } else if e.id.is_some() {
            "留空恢复自动标题"
        } else {
            ""
        };
        layer.push_text(
            atlas,
            hint,
            x + 18.,
            y + 98.,
            11.,
            if e.error.is_empty() {
                TEXT_SECONDARY
            } else {
                0xF85149
            },
            1.,
            false,
            false,
            Some(w - 36.),
        );
        super::menu::footer(layer, atlas, ui, hits, [x, y + height, w]);
        return;
    }
    let selected = m.selected.unwrap_or(0);
    let total = m.entries.len();
    let visible = total.min(((ui.height - 140.) / 40.).clamp(1., 9.) as usize);
    let start = selected.saturating_sub(visible / 2).min(total - visible);
    let w = (ui.width - 32.).clamp(256., 440.);
    let h = 54. + 40. * visible as f32 + super::menu::FOOTER;
    let x = ((ui.width - w) * 0.5).round();
    let y = ((ui.height - h) * 0.42 + ui.menu_motion.rise)
        .round()
        .max(8.);
    let layer = draw.add_layer(None);
    layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.46));
    layer.push_drop_shadow(x, y, w, h, 12., 28., 12., rgba_hex(0, 0.58));
    layer.push_gradient_rect(
        x,
        y,
        w,
        h,
        12.,
        rgba_hex(BG_L2, 1.),
        rgba_hex(BG_L1_FOCUSED, 1.),
        1.,
        rgba_hex(BORDER_STRONG, 0.95),
        0.08,
    );
    layer.push_text(
        atlas,
        super::i18n::t("工程", "Projects"),
        x + 18.,
        y + 13.,
        14.,
        TEXT_PRIMARY,
        1.,
        false,
        true,
        None,
    );
    let ssh=[x+w-114.,y+7.,102.,26.];
    layer.push_rounded_rect(ssh[0],ssh[1],ssh[2],ssh[3],6.,rgba_hex(ACCENT_PRIMARY,0.14),0.,[0.;4]);
    layer.push_text(atlas,super::i18n::t("＋ SSH 工程   O","+ SSH Project  O"),ssh[0]+8.,ssh[1]+5.,11.,ACCENT_PRIMARY,1.,false,true,None);
    hits.push(HitRegion{rect:ssh,target:HitTarget::Hosts});
    layer.push_rect(x + 14., y + 39., w - 28., 1., rgba_hex(BORDER_SUBTLE, 0.72));
    for (i, (name, count, cold)) in m.entries.iter().enumerate().skip(start).take(visible) {
        let top = y + 44. + (i - start) as f32 * 40.;
        let rect = [x + 8., top, w - 16., 38.];
        if i == selected || point_in_rect(ui.hover_pos, rect) {
            let row_y = top + if i == selected {
                ui.menu_motion.offset(selected, i - start, visible, 40.)
            } else {
                0.
            };
            layer.push_gradient_rect(
                rect[0],
                row_y,
                rect[2],
                38.,
                7.,
                if i == selected { rgba_hex(ACCENT_PRIMARY, 0.2) } else { rgba_hex(BG_HOVER, 0.72) },
                if i == selected { rgba_hex(ACCENT_PRIMARY, 0.11) } else { rgba_hex(BG_HOVER, 0.55) },
                if i == selected { 1. } else { 0. },
                if i == selected { rgba_hex(ACCENT_PRIMARY, 0.35) } else { [0.; 4] },
                if i == selected { 0.05 } else { 0. },
            );
            if i == selected {
                layer.push_rounded_rect(rect[0] + 1., row_y + 8., 2.5, 22., 1.25, rgba_hex(ACCENT_PRIMARY, 0.95), 0., [0.; 4]);
            }
        }
        let active = *name == m.current;
        let mut label = name.clone();
        while atlas.measure_text_width(&label, 13., false) > w - 182. && !label.is_empty() {
            label.pop();
        }
        if label != *name {
            label.push('…')
        }
        layer.push_text(
            atlas,
            &label,
            x + 18.,
            text_y_centered(top, 38., 13.),
            13.,
            TEXT_PRIMARY,
            1.,
            false,
            active,
            None,
        );
        let status = if active {
            super::i18n::t("当前", "Active")
        } else if *cold {
            super::i18n::t("已保存", "Saved")
        } else {
            super::i18n::t("后台", "Live")
        };
        let info = if m.destinations.contains_key(&i){
            if *cold {format!("SSH   ·   {status}")} else {format!("SSH   ·   {count}   ·   {status}")}
        } else if super::i18n::is_en() {
            if total == 1 { format!("{count} panes") } else { format!("{count} panes   ·   {status}") }
        } else if total == 1 {
            format!("{count} 个面板")
        } else {
            format!("{count} 个面板   ·   {status}")
        };
        let ww = atlas.measure_text_width(&info, 11., false);
        layer.push_text(
            atlas,
            &info,
            x + w - 20. - ww,
            text_y_centered(top, 38., 11.),
            11.,
            TEXT_SECONDARY,
            1.,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect,
            target: HitTarget::ProjectRow(i),
        });
    }
    super::menu::footer(layer, atlas, ui, hits, [x, y + h, w]);
}

#[derive(Clone, Debug)]
pub struct Handoff {
    pub binding: nlsh_telemetry::AgentProcessBinding,
    pub source: nlsh_telemetry::history::Reference,
    pub inherited: usize,
    pub target: nlsh_core::AgentKind,
    pub project: String,
    pub scroll: usize,
}

fn render_handoff(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    e: &Editor,
    h: &Handoff,
    ime: &mut [f32; 4],
    hits: &mut Vec<HitRegion>,
) {
    let w = (ui.width - 32.).clamp(280., 648.);
    let inner_w = w - 36.;
    let compact = inner_w < 380.;
    let card_h = if compact { 38. } else { 56. };
    let line_h = 21.;
    let max_line_w = (inner_w - 34.).max(40.);

    // 先折行，再由实际行数决定输入框与弹窗高度（默认 2 行，最多 7 行自动撑高，超限滚动）。
    let mut text = e.text.clone();
    if let Some((pre, _)) = &ui.ime_preedit {
        text.push_str(pre);
    }
    let placeholder = text.is_empty();
    if placeholder {
        text.push_str(super::i18n::t(
            "留空仅传引用，接手方按需读取",
            "Leave blank to pass session refs only.",
        ));
    }
    let mut lines = vec![String::new()];
    let mut width = 0.;
    for c in text.chars() {
        if c == '\n' {
            lines.push(String::new());
            width = 0.;
            continue;
        }
        let cw = atlas.measure_text_width(&c.to_string(), 13., false);
        if width + cw > max_line_w && !lines.last().unwrap().is_empty() {
            lines.push(String::new());
            width = 0.;
        }
        lines.last_mut().unwrap().push(c);
        width += cw;
    }

    let fixed_h = 54. + card_h + 14. + 22. + 38. + super::menu::FOOTER;
    let max_box_h = (ui.height - 32. - fixed_h).max(46.);
    let max_lines = ((max_box_h - 22.) / line_h).floor().clamp(1., 7.) as usize;
    let min_lines = 2usize.min(max_lines);
    let shown_lines = if placeholder {
        min_lines
    } else {
        lines.len().clamp(min_lines, max_lines)
    };
    let box_h = (shown_lines as f32 * line_h + 22.).min(max_box_h);
    let height = (fixed_h + box_h).min((ui.height - 24.).max(180.));

    let x = ((ui.width - w) * 0.5).round();
    let y = ((ui.height - height) * 0.42).max(8.).round();
    let layer = draw.add_layer(None);
    layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.52));
    layer.push_drop_shadow(x, y, w, height, 12., 30., 14., rgba_hex(0, 0.6));
    layer.push_gradient_rect(
        x,
        y,
        w,
        height,
        12.,
        rgba_hex(BG_L2, 1.),
        rgba_hex(BG_L1_FOCUSED, 1.),
        1.,
        rgba_hex(BORDER_STRONG, 0.95),
        0.085,
    );
    super::menu::footer(layer, atlas, ui, hits, [x, y + height, w]);
    let body_h = height - super::menu::FOOTER;

    // 顶部标题与引用数量胶囊
    let heading = super::i18n::t("交接工作", "Handoff Session");
    layer.push_text(
        atlas,
        heading,
        x + 20.,
        y + 14.,
        15.,
        TEXT_PRIMARY,
        1.,
        false,
        true,
        None,
    );
    let ref_badge = if super::i18n::is_en() {
        format!("{} refs", 1 + h.inherited)
    } else {
        format!("{} 份引用", 1 + h.inherited)
    };
    let rbw = atlas.measure_text_width(&ref_badge, 10.5, false) + 14.;
    let rbx = x + w - 18. - rbw;
    layer.push_rounded_rect(
        rbx,
        y + 14.,
        rbw,
        20.,
        5.,
        rgba_hex(BG_L3, 0.85),
        0.75,
        rgba_hex(BORDER_SUBTLE, 0.95),
    );
    layer.push_text(
        atlas,
        &ref_badge,
        rbx + 7.,
        text_y_centered(y + 14., 20., 10.5),
        10.5,
        TEXT_SECONDARY,
        1.,
        false,
        false,
        None,
    );
    layer.push_rect(x + 16., y + 43., w - 32., 1., rgba_hex(BORDER_SUBTLE, 0.72));

    // 可视化来源 → 目标 Agent 流向卡片
    let src_agent = h.binding.agent.unwrap_or(nlsh_core::AgentKind::Shell);
    let src_col = focus_edge_color(src_agent);
    let dst_col = focus_edge_color(h.target);
    let card_y = y + 54.;
    let inner_x = x + 18.;

    if compact {
        let label = format!(
            "{} · {}  →  {}",
            e.id.unwrap_or(nlsh_core::PaneId(0)),
            src_agent.display_name(),
            h.target.display_name()
        );
        layer.push_gradient_rect(
            inner_x,
            card_y,
            inner_w,
            38.,
            8.,
            rgba_hex(BG_L3, 0.55),
            rgba_hex(BG_L1, 0.65),
            0.75,
            rgba_hex(BORDER_SUBTLE, 0.9),
            0.05,
        );
        layer.push_text(
            atlas,
            &label,
            inner_x + 12.,
            text_y_centered(card_y, 38., 12.5),
            12.5,
            TEXT_PRIMARY,
            1.,
            false,
            true,
            Some(inner_w - 24.),
        );
    } else {
        let gap = 42.;
        let cw = (inner_w - gap) * 0.5;
        let left_x = inner_x;
        let right_x = inner_x + cw + gap;

        // 来源 Agent 卡
        layer.push_gradient_rect(
            left_x,
            card_y,
            cw,
            card_h,
            9.,
            rgba_hex(src_col, 0.14),
            rgba_hex(src_col, 0.05),
            0.85,
            rgba_hex(src_col, 0.34),
            0.06,
        );
        let plate_sz = 30.;
        let plate_y = card_y + (card_h - plate_sz) * 0.5;
        layer.push_rounded_rect(
            left_x + 12.,
            plate_y,
            plate_sz,
            plate_sz,
            7.,
            rgba_hex(src_col, 0.18),
            0.75,
            rgba_hex(src_col, 0.32),
        );
        if !super::cockpit::draw_agent_mark(
            layer,
            atlas,
            src_agent,
            ui.ascii_icons,
            [left_x + 19., card_y + card_h * 0.5],
            16.,
            1.,
        ) {
            layer.push_text(
                atlas,
                "◇",
                left_x + 20.,
                text_y_centered(plate_y, plate_sz, 15.),
                15.,
                src_col,
                1.,
                false,
                false,
                None,
            );
        }
        let mut sx = left_x + 52.;
        if let Some(pid) = e.id {
            sx += super::cockpit::pane_badge(
                layer,
                atlas,
                pid,
                [sx, card_y + 20.],
                src_col,
                true,
                1.,
            ) + 6.;
        }
        layer.push_text(
            atlas,
            src_agent.display_name(),
            sx,
            text_y_centered(card_y + 11., 18., 12.5),
            12.5,
            TEXT_PRIMARY,
            1.,
            false,
            true,
            Some((left_x + cw - sx - 10.).max(20.)),
        );
        let sid_short = if h.source.session_id.chars().count() > 14 {
            format!(
                "{}…",
                h.source.session_id.chars().take(12).collect::<String>()
            )
        } else {
            h.source.session_id.clone()
        };
        let sub_src = format!("{} · {}", h.project, sid_short);
        layer.push_text(
            atlas,
            &sub_src,
            left_x + 52.,
            text_y_centered(card_y + 30., 18., 10.5),
            10.5,
            TEXT_MUTED,
            1.,
            false,
            false,
            Some((cw - 62.).max(20.)),
        );

        // 中间圆形流向箭头徽章
        let mid_cx = left_x + cw + gap * 0.5;
        let mid_cy = card_y + card_h * 0.5;
        layer.push_rect(left_x + cw + 3., mid_cy - 0.5, 8., 1., rgba_hex(src_col, 0.4));
        layer.push_rect(right_x - 11., mid_cy - 0.5, 8., 1., rgba_hex(dst_col, 0.4));
        layer.push_gradient_rect(
            mid_cx - 13.,
            mid_cy - 13.,
            26.,
            26.,
            13.,
            rgba_hex(BG_L3, 0.98),
            rgba_hex(BG_L2, 0.98),
            0.85,
            rgba_hex(BORDER_STRONG, 0.95),
            0.07,
        );
        let arrow = "→";
        let aw = atlas.measure_text_width_bold(arrow, 13., false, true);
        layer.push_text(
            atlas,
            arrow,
            mid_cx - aw * 0.5,
            text_y_centered(mid_cy - 13., 26., 13.),
            13.,
            TEXT_PRIMARY,
            0.95,
            false,
            true,
            None,
        );

        // 接手 Agent 卡
        layer.push_gradient_rect(
            right_x,
            card_y,
            cw,
            card_h,
            9.,
            rgba_hex(dst_col, 0.16),
            rgba_hex(dst_col, 0.06),
            0.85,
            rgba_hex(dst_col, 0.42),
            0.07,
        );
        layer.push_rounded_rect(
            right_x + 12.,
            plate_y,
            plate_sz,
            plate_sz,
            7.,
            rgba_hex(dst_col, 0.2),
            0.75,
            rgba_hex(dst_col, 0.36),
        );
        if !super::cockpit::draw_agent_mark(
            layer,
            atlas,
            h.target,
            ui.ascii_icons,
            [right_x + 19., card_y + card_h * 0.5],
            16.,
            1.,
        ) {
            layer.push_text(
                atlas,
                "◇",
                right_x + 20.,
                text_y_centered(plate_y, plate_sz, 15.),
                15.,
                dst_col,
                1.,
                false,
                false,
                None,
            );
        }
        layer.push_text(
            atlas,
            h.target.display_name(),
            right_x + 52.,
            text_y_centered(card_y + 11., 18., 12.5),
            12.5,
            TEXT_PRIMARY,
            1.,
            false,
            true,
            Some((cw - 62.).max(20.)),
        );
        layer.push_text(
            atlas,
            super::i18n::t("新开接手面板", "Opens new pane"),
            right_x + 52.,
            text_y_centered(card_y + 30., 18., 10.5),
            10.5,
            TEXT_SECONDARY,
            0.9,
            false,
            false,
            Some((cw - 62.).max(20.)),
        );
    }

    // 补充指令标签行 + 字数进度胶囊
    let label_y = card_y + if compact { 48. } else { card_h + 14. };
    layer.push_text(
        atlas,
        super::i18n::t("补充指令", "Note (optional)"),
        inner_x,
        label_y,
        11.5,
        TEXT_SECONDARY,
        1.,
        false,
        true,
        None,
    );
    let char_count = e.text.chars().count();
    let count_lbl = format!("{char_count} / 640");
    let count_col = if char_count >= 640 {
        STATUS_RED
    } else if char_count >= 560 {
        STATUS_ORANGE
    } else {
        TEXT_MUTED
    };
    let cw_lbl = atlas.measure_text_width(&count_lbl, 10.5, true);
    layer.push_text(
        atlas,
        &count_lbl,
        inner_x + inner_w - cw_lbl,
        label_y,
        10.5,
        count_col,
        1.,
        true,
        false,
        None,
    );

    // 内凹多行自适应输入框（超限滚动 + 极细 3px 圆角滚动条）
    let box_y = label_y + 22.;
    let box_h = (y + body_h - 38. - box_y).max(46.);
    layer.push_rounded_rect(
        inner_x,
        box_y,
        inner_w,
        box_h,
        9.,
        rgba_hex(
            if e.replace { ACCENT_PRIMARY } else { BG_L0 },
            if e.replace { 0.14 } else { 1. },
        ),
        1.,
        rgba_hex(if e.replace { ACCENT_PRIMARY } else { BORDER_SUBTLE }, 0.95),
    );
    let visible = ((box_h - 22.) / line_h).floor().max(1.) as usize;
    let start = lines.len().saturating_sub(visible + h.scroll);
    let row = lines.len().saturating_sub(start + 1).min(visible - 1);
    let cur_x = inner_x + 15. + if placeholder { 0. } else { width };
    let cur_y = box_y + 12. + line_h * row as f32;
    *ime = [cur_x, cur_y, 2., 18.];
    for (i, line) in lines.iter().skip(start).take(visible).enumerate() {
        layer.push_text(
            atlas,
            line,
            inner_x + 15.,
            box_y + 12. + line_h * i as f32,
            13.,
            if placeholder {
                TEXT_MUTED
            } else {
                TEXT_PRIMARY
            },
            1.,
            false,
            false,
            Some(max_line_w + 4.),
        );
    }
    if lines.len() > visible {
        let track_x = inner_x + inner_w - 7.;
        let track_y = box_y + 9.;
        let track_h = (box_h - 18.).max(16.);
        let thumb_h = (track_h * (visible as f32 / lines.len() as f32)).max(18.).min(track_h);
        let max_scroll = (lines.len() - visible) as f32;
        let thumb_y = track_y + (track_h - thumb_h) * (start as f32 / max_scroll).clamp(0., 1.);
        layer.push_rounded_rect(track_x, track_y, 3., track_h, 1.5, rgba_hex(BORDER_SUBTLE, 0.45), 0., [0.; 4]);
        layer.push_rounded_rect(track_x, thumb_y, 3., thumb_h, 1.5, rgba_hex(TEXT_MUTED, 0.72), 0., [0.; 4]);
    }
    if !e.replace && !placeholder {
        layer.push_rounded_rect(cur_x + 1., cur_y + 1., 2., 16., 1., rgba_hex(ACCENT_PRIMARY, 1.), 0., [0.; 4]);
    } else if placeholder {
        layer.push_rounded_rect(inner_x + 12., box_y + 13., 2., 16., 1., rgba_hex(ACCENT_PRIMARY, 1.), 0., [0.; 4]);
    }

    let hint = if !e.error.is_empty() {
        e.error.as_str()
    } else {
        super::i18n::t(
            "可读取原会话与工具记录 · 原面板保留",
            "Reads source logs · Original pane kept",
        )
    };
    layer.push_text(
        atlas,
        hint,
        inner_x,
        y + body_h - 26.,
        11.5,
        if e.error.is_empty() {
            TEXT_MUTED
        } else {
            STATUS_RED
        },
        1.,
        false,
        false,
        Some(inner_w),
    );
}
