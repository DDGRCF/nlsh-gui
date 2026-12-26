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
            Some(ProjectAction::New) => "新建工程",
            Some(ProjectAction::Save) => "保存为工程",
            Some(ProjectAction::Move(_)) => "移入工程",
            None if e.id.is_some() => "面板标题",
            None => "重命名工程",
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
        "工程",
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
    layer.push_text(atlas,"＋ SSH 工程   O",ssh[0]+8.,ssh[1]+5.,11.,ACCENT_PRIMARY,1.,false,true,None);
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
            "当前"
        } else if *cold {
            "已保存"
        } else {
            "后台"
        };
        let info = if m.destinations.contains_key(&i){
            if *cold {format!("SSH   ·   {status}")} else {format!("SSH   ·   {count}   ·   {status}")}
        } else if total==1 {format!("{count} 个面板")}else{format!("{count} 个面板   ·   {status}")};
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
    let w = (ui.width - 32.).clamp(260., 630.);
    let height = (ui.height - 24.).clamp(224., 400. + super::menu::FOOTER);
    let x = (ui.width - w) * 0.5;
    let y = ((ui.height - height) * 0.42).max(0.);
    let layer = draw.add_layer(None);
    layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.52));
    layer.push_drop_shadow(x, y, w, height, 12., 28., 12., rgba_hex(0, 0.6));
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
    super::menu::footer(layer, atlas, ui, hits, [x, y + height, w]);
    let height = height - super::menu::FOOTER;
    let title = format!(
        "交接工作    {} · {}   →   {}",
        e.id.unwrap(),
        h.binding.agent.unwrap().display_name(),
        h.target.display_name()
    );
    layer.push_text(
        atlas,
        &title,
        x + 18.,
        y + 16.,
        15.,
        TEXT_PRIMARY,
        1.,
        false,
        true,
        Some(w - 36.),
    );
    let path = format!(
        "{}    {}    ·    {} 份会话引用",
        h.project,
        h.source.session_id,
        1 + h.inherited
    );
    layer.push_text(
        atlas,
        &path,
        x + 18.,
        y + 45.,
        12.,
        TEXT_SECONDARY,
        1.,
        false,
        false,
        Some(w - 36.),
    );
    layer.push_rounded_rect(
        x + 16.,
        y + 72.,
        w - 32.,
        height - 121.,
        8.,
        rgba_hex(
            if e.replace { ACCENT_PRIMARY } else { BG_L0 },
            if e.replace { 0.18 } else { 1. },
        ),
        1.,
        rgba_hex(if e.replace { ACCENT_PRIMARY } else { BORDER_SUBTLE }, 0.95),
    );
    let mut text = e.text.clone();
    if let Some((pre, _)) = &ui.ime_preedit {
        text.push_str(pre);
    }
    let placeholder = text.is_empty();
    if placeholder {
        text.push_str("可选补充指令。留空只传会话引用，接手方按需读取。");
    } else if !e.replace {
        text.push('│');
    }
    let mut lines = vec![String::new()];
    let mut width = 0.;
    for c in text.chars() {
        let cw = atlas.measure_text_width(&c.to_string(), 13., false);
        if width + cw > w - 62. {
            lines.push(String::new());
            width = 0.;
        }
        lines.last_mut().unwrap().push(c);
        width += cw;
    }
    let visible = ((height - 141.) / 20.).floor().max(1.) as usize;
    let start = lines.len().saturating_sub(visible + h.scroll);
    let row = lines.len().saturating_sub(start + 1).min(visible - 1);
    *ime = [
        x + 28. + if placeholder { 0. } else { width },
        y + 82. + 20. * row as f32,
        2.,
        20.,
    ];
    for (i, line) in lines.iter().skip(start).take(visible).enumerate() {
        layer.push_text(
            atlas,
            line,
            x + 28.,
            y + 82. + 20. * i as f32,
            13.,
            if placeholder {
                TEXT_SECONDARY
            } else {
                TEXT_PRIMARY
            },
            1.,
            false,
            false,
            Some(w - 54.),
        );
    }
    let hint = if !e.error.is_empty() {
        e.error.clone()
    } else {
        format!(
            "{} / 640   接手方可读取原会话及工具记录。原面板保留。",
            e.text.chars().count()
        )
    };
    layer.push_text(
        atlas,
        &hint,
        x + 18.,
        y + height - 35.,
        11.5,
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
}
