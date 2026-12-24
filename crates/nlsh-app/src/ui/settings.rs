use super::cockpit::{point_in_rect, text_y_centered, HitRegion, HitTarget, UiState};
use crate::render::{theme::*, DrawList, GlyphAtlas};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Appearance {
    pub terminal_font: String,
    pub interface_font: String,
    pub size: f32,
    pub motion: bool,
    pub collect_feedback: bool,
    pub model_enabled: bool,
    pub model_path: Option<PathBuf>,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            terminal_font: String::new(),
            interface_font: String::new(),
            size: 13.5,
            motion: true,
            collect_feedback: false,
            model_enabled: true,
            model_path: None,
        }
    }
}
pub fn path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| nlsh_core::config::home_dir().join(".config"))
        .join("nlsh-gui/appearance.toml")
}
impl Appearance {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = match fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        let s: Self = toml::from_str(&raw)?;
        anyhow::ensure!((10.0..=24.0).contains(&s.size), "字号应为 10 到 24");
        Ok(s)
    }
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = toml::to_string(self)?;
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = f
            .write_all(text.as_bytes())
            .and_then(|_| f.sync_all())
            .and_then(|_| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        Ok(result?)
    }
    pub fn apply(&self, atlas: &mut GlyphAtlas, ui: &mut UiState) {
        atlas.set_families(&self.terminal_font, &self.interface_font);
        atlas.set_font_size(self.size);
        ui.motion.enabled = self.motion;
    }
}
#[derive(Clone, Debug)]
pub struct Editor {
    pub before: Appearance,
    pub draft: Appearance,
    pub row: usize,
    pub error: Option<&'static str>,
    pub model_default: String,
    pub model_locked: bool,
    fonts: [Vec<String>; 2],
}
impl Editor {
    pub fn new(saved: &Appearance, atlas: &GlyphAtlas) -> Self {
        let mut draft = saved.clone();
        draft.size = atlas.mono_font_size;
        Self {
            before: draft.clone(),
            draft,
            row: 0,
            error: None,
            model_default: "默认模型".into(),
            model_locked: false,
            fonts: [atlas.family_names(true), atlas.family_names(false)],
        }
    }
    pub fn step(&mut self, row: usize, delta: i32) {
        self.error = None;
        self.row = row;
        match row {
            0 | 1 => {
                let list = &self.fonts[row];
                let value = if row == 0 {
                    &mut self.draft.terminal_font
                } else {
                    &mut self.draft.interface_font
                };
                let i = list.iter().position(|s| s == value).unwrap_or(0) as i32;
                *value = list[(i + delta).rem_euclid(list.len() as i32) as usize].clone();
            }
            2 => self.draft.size = (self.draft.size + delta as f32 * 0.5).clamp(10., 24.),
            5 if !self.model_locked => {
                if delta > 0 && self.draft.model_enabled && self.draft.model_path.is_some() {
                    self.draft.model_path = None;
                } else {
                    self.draft.model_enabled = !self.draft.model_enabled;
                }
            }
            4 => self.draft.collect_feedback = !self.draft.collect_feedback,
            3 => self.draft.motion = !self.draft.motion,
            _ => {}
        }
    }
}
pub fn render(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    e: &Editor,
) {
    let w = (ui.width - 24.).clamp(260., 460.);
    let h = (ui.height - 16.).clamp(214., 408. + super::menu::FOOTER);
    let x = ((ui.width - w) * 0.5).round();
    let y = ((ui.height - h) * 0.43 + ui.menu_motion.rise)
        .round()
        .min(ui.height - h - 6.);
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
        "设置",
        x + 18.,
        y + 13.,
        15.,
        TEXT_PRIMARY,
        1.,
        false,
        true,
        None,
    );
    let sub = e.error.unwrap_or("");
    let sw = atlas.measure_text_width(sub, 11., false);
    layer.push_text(
        atlas,
        sub,
        x + w - 18. - sw,
        y + 16.,
        11.,
        if e.error.is_some() {
            0xF85149
        } else {
            TEXT_MUTED
        },
        1.,
        false,
        false,
        None,
    );
    let values = [
        atlas.mono_family.clone(),
        atlas.sans_family.clone(),
        format!("{:.1} px", e.draft.size),
        if e.draft.motion {
            "开启".into()
        } else {
            "关闭".into()
        },
        if e.draft.collect_feedback {
            "仅本机".into()
        } else {
            "关闭".into()
        },
        if e.model_locked {
            e.model_default.clone()
        } else if !e.draft.model_enabled {
            "关闭".into()
        } else if let Some(path) = &e.draft.model_path {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            e.model_default.clone()
        },
    ];
    super::menu::footer(layer, atlas, ui, hits, [x, y + h, w]);
    let h = h - super::menu::FOOTER;
    layer.push_rect(x + 14., y + 38., w - 28., 1., rgba_hex(BORDER_SUBTLE, 0.72));
    let preview = h >= 350.;
    let step = (h - 94. - if preview { 42. } else { 0. }) / values.len() as f32;
    for (i, title) in [
        "终端字体",
        "界面字体",
        "终端字号",
        "面板动画",
        "记录指令",
        "面板模型",
    ]
    .iter()
    .enumerate()
    {
        let top = y + 42. + i as f32 * step;
        if e.row == i {
            let row_y = top + ui.menu_motion.offset(i, i, values.len(), step);
            layer.push_gradient_rect(
                x + 10.,
                row_y,
                w - 20.,
                step - 2.,
                7.,
                rgba_hex(ACCENT_PRIMARY, 0.2),
                rgba_hex(ACCENT_PRIMARY, 0.11),
                1.,
                rgba_hex(ACCENT_PRIMARY, 0.35),
                0.05,
            );
            layer.push_rounded_rect(
                x + 11.,
                row_y + 7.,
                2.5,
                (step - 16.).max(8.),
                1.25,
                rgba_hex(ACCENT_PRIMARY, 0.95),
                0.,
                [0.; 4],
            );
        }
        let ty = text_y_centered(top, step - 2., 12.);
        layer.push_text(
            atlas,
            title,
            x + 19.,
            ty,
            12.,
            TEXT_SECONDARY,
            1.,
            false,
            false,
            None,
        );
        let mut value = values[i].clone();
        let width = w - 166.;
        if atlas.measure_text_width(&value, 12., false) > width {
            while !value.is_empty() && atlas.measure_text_width(&value, 12., false) > width - 14. {
                value.pop();
            }
            value.push('…');
        }
        let tw = atlas.measure_text_width(&value, 12., false);
        layer.push_text(
            atlas,
            &value,
            x + 112. + (width - tw) * 0.5,
            ty,
            12.,
            TEXT_PRIMARY,
            1.,
            false,
            false,
            None,
        );
        for (j, (left, label)) in [(x + 80., "‹"), (x + w - 46., "›")].into_iter().enumerate() {
            let rect = [left, top, 32., step - 2.];
            let hover = point_in_rect(ui.hover_pos, rect);
            layer.push_text(
                atlas,
                label,
                left + 12.,
                text_y_centered(top, step - 2., 18.),
                18.,
                if hover { ACCENT_PRIMARY } else if e.row==i { TEXT_SECONDARY } else {TEXT_MUTED},
                1.,
                false,
                true,
                None,
            );
            hits.push(HitRegion {
                rect,
                target: HitTarget::Setting(i * 2 + j),
            });
        }
    }
    if preview {
        let py = y + h - 94.;
        layer.push_rounded_rect(
            x + 12.,
            py + 4.,
            w - 24.,
            34.,
            7.,
            rgba_hex(BG_L0, 1.),
            1.,
            rgba_hex(BORDER_SUBTLE, 0.9),
        );
        layer.push_text(
            atlas,
            "Aa  0O  1Il  ~ / 工作区",
            x + 22.,
            text_y_centered(py + 4., 34., e.draft.size),
            e.draft.size,
            TEXT_PRIMARY,
            1.,
            true,
            false,
            Some(w - 44.),
        );
    }
    for (i, (left, label)) in [
        (x + 12., "恢复默认"),
        (x + w - 158., "取消"),
        (x + w - 84., "保存"),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = [left, y + h - 44., 70., 31.];
        let hover = point_in_rect(ui.hover_pos, rect);
        let primary = i == 2;
        layer.push_rounded_rect(
            left,
            rect[1],
            70.,
            31.,
            6.,
            if primary {
                rgba_hex(ACCENT_PRIMARY, if hover { 0.3 } else { 0.2 })
            } else {
                rgba_hex(if hover { BG_HOVER } else { BG_L3 }, 0.92)
            },
            0.85,
            if primary {
                rgba_hex(ACCENT_PRIMARY, if hover { 0.72 } else { 0.48 })
            } else {
                rgba_hex(BORDER_SUBTLE, 0.95)
            },
        );
        let tw = atlas.measure_text_width_bold(label, 12., false, primary);
        layer.push_text(
            atlas,
            label,
            left + (70. - tw) * 0.5,
            text_y_centered(rect[1], 31., 12.),
            12.,
            if primary || hover { TEXT_PRIMARY } else { TEXT_SECONDARY },
            1.,
            false,
            primary,
            None,
        );
        hits.push(HitRegion {
            rect,
            target: HitTarget::Setting(12 + i),
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferences_round_trip() {
        let p = std::env::temp_dir().join(format!("nlsh-{}.toml", uuid::Uuid::new_v4()));
        assert_eq!(Appearance::load(&p).unwrap(), Appearance::default());
        let s = Appearance {
            terminal_font: "Example Mono".into(),
            interface_font: "测试".into(),
            size: 15.,
            motion: false,
            collect_feedback: true,
            model_enabled: false,
            model_path: Some("/tmp/test.gguf".into()),
        };
        s.save(&p).unwrap();
        assert_eq!(Appearance::load(&p).unwrap(), s);
        fs::write(&p, "size = 0.0").unwrap();
        assert!(Appearance::load(&p).is_err());
        fs::remove_file(p).unwrap();
    }
}

#[cfg(test)]
#[test]
fn appearance_preview_and_cancel() {
    let mut atlas = GlyphAtlas::new(13.5);
    let mut ui = UiState::default();
    let original = atlas.sans_family.clone();
    let mut e = Editor::new(&Appearance::default(), &atlas);
    e.step(1, 1);
    e.step(2, 1);
    e.step(3, 1);
    e.draft.apply(&mut atlas, &mut ui);
    assert_eq!(atlas.mono_font_size, 14.);
    assert!(!ui.motion.enabled);
    for (width, height) in [(360., 260.), (1200., 800.)] {
        ui.width = width;
        ui.height = height;
        let mut hits = vec![];
        ui.settings = Some(e.clone());
        render(&mut DrawList::default(), &mut atlas, &ui, &mut hits, &e);
        assert_eq!(hits.len(), 16);
        for h in hits {
            let [x, y, w, h] = h.rect;
            assert!(x >= 0. && y >= 0. && x + w <= width && y + h <= height);
        }
    }
    e.before.apply(&mut atlas, &mut ui);
    assert_eq!(atlas.mono_font_size, 13.5);
    assert_eq!(atlas.sans_family, original);
    assert!(ui.motion.enabled);
}
