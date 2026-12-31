//! Common menu motion and contextual help. Input and hit testing always use
//! the current selection, never the animated highlight.
use super::cockpit::{HitRegion, HitTarget, UiState};
use crate::render::{theme::*, DrawLayer, DrawList, GlyphAtlas};

pub(crate) const FOOTER: f32 = 30.;
type Shortcuts = &'static [(&'static str, &'static str)];
use winit::keyboard::{Key, ModifiersState, NamedKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menu {
    Launch,
    Projects,
    Picker,
    Notices,
    Settings,
    Git,
    Diff,
    Run,
    Trust,
    Share,
    Edit,
    Handoff,
    Files,
    Search,
}
use Menu::*;

impl Menu {
    pub fn current(ui: &UiState) -> Option<Self> {
        if ui.run_focused() {
            return Some(ui.runs.menu().0);
        }
        if ui.settings.is_some() {
            return Some(Settings);
        }
        if let Some(e) = &ui.projects.editor {
            return Some(if e.handoff.is_some() { Handoff } else { Edit });
        }
        if ui.agent_menu_open {
            return Some(Launch);
        }
        if ui.projects.selected.is_some() {
            return Some(Projects);
        }
        if ui.explorer.active {
            return Some(if ui.explorer.query.is_some() {
                Search
            } else {
                Files
            });
        }
        if ui.notices.open {
            return Some(Notices);
        }
        if let Some(g) = &ui.git_picker {
            return Some(if g.full { Diff } else { Git });
        }
        ui.picker.as_ref().map(|_| Picker)
    }

    fn typing(self) -> bool {
        matches!(self, Launch | Git | Edit | Handoff | Search)
    }
    pub fn help_key(self, ui: &UiState, k: &Key, mods: ModifiersState) -> bool {
        if self.more(ui).is_empty() {
            return false;
        }
        if mods.is_empty() && matches!(k, Key::Named(NamedKey::F1)) {
            return true;
        }
        if self.typing() {
            return false;
        }
        let Key::Character(c) = k else { return false };
        ((mods.is_empty() || mods == ModifiersState::SHIFT) && (c == "H" || c == "?"))
            || (mods.is_empty()
                && c == "h"
                && matches!(self, Projects | Run | Share | Trust | Diff))
    }
    fn actions(self, ui: &UiState, _layout: &nlsh_layout::LayoutTree) -> Shortcuts {
        let keys = self.more(ui);
        if self != Run {
            return keys;
        }
        match ui.runs.selected_job() {
            None => &keys[..1],
            Some(job) if job.code.is_some() => &keys[..2],
            Some(_) => keys,
        }
    }

    // Only forward advertised commands. Never let arbitrary keys reach the terminal.
    pub fn help_action(
        self,
        ui: &UiState,
        layout: &nlsh_layout::LayoutTree,
        k: &Key,
        mods: ModifiersState,
    ) -> bool {
        if self == Files
            && mods == ModifiersState::SHIFT
            && matches!(k,Key::Character(c) if c.eq_ignore_ascii_case("l"))
        {
            return true;
        }
        if self == Notices && mods == ModifiersState::SHIFT {
            return matches!(k, Key::Character(c) if matches!(c.as_str(), "G" | "g" | "R" | "r"))
                || matches!(k, Key::Named(NamedKey::Tab));
        }
        if mods == ModifiersState::CONTROL {
            return match k {
                Key::Character(c) if c == "v" => {
                    matches!(self, Edit | Handoff)
                        || (self == Settings
                            && ui
                                .settings
                                .as_ref()
                                .is_some_and(|e| e.row == super::settings::MODEL_ROW && !e.model_locked))
                }
                Key::Character(c) if c == "f" => self == Files,
                Key::Character(c) if c == "a" => matches!(self, Edit | Handoff | Files | Search),
                Key::Character(c) if c == "n" || c == "p" => self == Search,
                Key::Character(c) if (c == "d" || c == "u") => self == Notices,
                Key::Named(NamedKey::Enter) => self == Files && ui.model_available,
                _ => false,
            };
        }
        if !mods.is_empty() {
            return false;
        }
        match k {
            Key::Named(NamedKey::PageUp | NamedKey::PageDown) => matches!(self, Git | Diff | Notices),
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => self == Handoff,
            Key::Named(NamedKey::Backspace) => self == Picker,
            Key::Named(NamedKey::Enter) => matches!(self, Diff | Files),
            Key::Named(NamedKey::Tab) => matches!(self, Settings | Files | Notices),
            Key::Named(NamedKey::Space) => matches!(self, Git | Notices),
            Key::Character(c) if c == " " => matches!(self, Git | Notices),
            Key::Character(c)
                if self == Notices && matches!(c.as_str(), "1" | "2" | "3" | "4") =>
            {
                true
            }
            Key::Character(c)
                if self == Picker && c.len() == 1 && c.as_bytes()[0].is_ascii_digit() =>
            {
                true
            }
            Key::Character(c) if !self.typing() => self
                .actions(ui, layout)
                .iter()
                .any(|(key, _)| key.split(" / ").any(|s| s == c.as_str())),
            _ => false,
        }
    }
    fn common(self, ui: &UiState) -> Shortcuts {
        match self {
            Launch => &[("↑/↓", "选择"), ("Enter", "新建")],
            Files if !ui.explorer.marked.is_empty() => {
                &[("r", "改名"), ("d", "删除"), ("Esc", "取消")]
            }
            Files => &[("j/k", "移动"), ("Space", "多选")],
            Projects => &[("j/k", "移动"), ("Enter", "打开")],
            Picker => &[("j/k", "移动"), ("Enter", "切换")],
            Notices => &[("hjkl", "移动"), ("Enter", "跳转"), ("r", "已读/未读")],
            Settings => &[("j/k", "移动"), ("h/l", "调整"), ("Enter", "保存")],
            Git if ui.git_picker.as_ref().is_some_and(|g| g.indices.is_empty()) => {
                &[("输入", "筛选"), ("Esc", "关闭")]
            }
            Git => &[("↑↓", "移动"), ("Enter", "差异")],
            Diff => &[("j/k", "滚动"), ("Esc", "返回")],
            Run => &[("j/k", "移动"), ("Enter", "运行")],
            Trust => &[("Enter", "允许"), ("Esc", "取消")],
            Share => &[("j/k", "移动"), ("Enter", "填入")],
            Edit => &[("Enter", "确定"), ("Esc", "取消")],
            Handoff => &[("Tab", "切换"), ("Ctrl+Enter", "发送")],
            Search => &[("↑↓", "移动"), ("Enter", "打开")],
        }
    }

    fn more(self, ui: &UiState) -> Shortcuts {
        match self {
            Launch => &[("Ctrl+N / P", "下一个或上一个"), ("Ctrl+Enter", "悬浮新建"), ("Alt+T", "从终端打开堆叠新建")],
            Projects => {
                if ui.projects.selected.is_some_and(|i|ui.projects.destinations.contains_key(&i)){
                    return &[("r","重命名"),("o","连接 SSH"),("d","移除链接，保留远端会话")];
                }
                let keys: Shortcuts = &[
                    ("r", "重命名"),
                    ("n", "新建工程"),
                    ("o", "连接 SSH"),
                    ("s", "保存当前布局"),
                    ("m", "移入当前面板"),
                ];
                if ui
                    .projects
                    .selected
                    .and_then(|i| ui.projects.entries.get(i))
                    .is_some_and(|e| e.0 == "桌面")
                {
                    &keys[1..]
                } else {
                    keys
                }
            }
            Picker => &[
                ("0–9", "按编号选择"),
                ("Backspace", "修改编号"),
                ("r", "改名"),
                ("f", "分叉"),
                ("h", "交接工作"),
            ],
            Notices => &[
                ("1–4", "切换分区"),
                ("g / G", "首项 / 末项"),
                ("Ctrl+D / U", "向下 / 向上翻页"),
                ("p", "全部 / 当前工程"),
                ("o", "展开 / 折叠已读"),
                ("t", "看板 / 事件流"),
                ("R / a", "全部标为已读"),
                ("m", "切换免打扰"),
                ("q", "关闭看板"),
            ],
            Settings if ui.settings.as_ref().is_some_and(|e| e.model_locked) => {
                &[("Tab", "下一项")]
            }
            Settings => &[("Tab", "下一项"), ("Ctrl+V", "模型行粘贴 GGUF 路径")],
            Git if ui.git_picker.as_ref().is_some_and(|g| g.indices.is_empty()) => &[],
            Git => &[
                ("输入文字", "筛选文件"),
                ("Space", "暂存或取消暂存"),
                ("PgUp / PgDn", "差异翻页"),
            ],
            Diff => &[("PgUp / PgDn", "翻页"), ("Enter", "返回列表")],
            Run => &[
                ("b", "切换底部停靠"),
                ("a", "分享日志路径"),
                ("x", "停止，再按强停"),
                ("r", "重启运行中的任务"),
            ],
            Trust | Share => &[],
            Edit => &[("Ctrl+A", "全选"), ("Ctrl+V", "粘贴")],
            Handoff => &[
                ("↑ / ↓", "滚动说明"),
                ("Ctrl+A", "全选"),
                ("Ctrl+V", "粘贴"),
            ],
            Files => {
                let keys: Shortcuts = &[
                    ("h / l", "上级或展开子项"),
                    ("Alt+hjkl / 1–9", "切换到面板"),
                    ("L", "进入所选目录"),
                    ("0", "返回初始目录"),
                    ("Tab / Enter", "展开或折叠"),
                    ("Space+hjkl", "连续多选，松开保留"),
                    ("Ctrl+A", "全选列表"),
                    ("r", "重命名"),
                    ("d", "移到回收站"),
                    ("i", "详细信息"),
                    ("/", "搜索"),
                    ("Ctrl+F","工程文件搜索"),
                    (".", "显示或隐藏点文件"),
                    ("y", "复制路径"),
                    ("Ctrl+Enter", "插入路径"),
                ];
                if ui.model_available {
                    keys
                } else {
                    &keys[..keys.len() - 1]
                }
            }
            Search => &[
                ("Ctrl+N / P", "下一个或上一个文件"),
                ("Ctrl+A", "选择匹配项"),
            ],
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Motion {
    kind: Option<Menu>,
    row: f32,
    pub rise: f32,
}
impl Motion {
    pub fn tick(ui: &mut UiState, dt: f32) -> bool {
        let kind = Menu::current(ui);
        if ui.menu_help != kind || ui.menu_help.is_some_and(|m| m.more(ui).is_empty()) {
            ui.menu_help = None;
        }
        let Some(kind) = kind else {
            ui.menu_motion = Self::default();
            return false;
        };
        let row = match kind {
            Launch => ui.agent_index,
            Files | Search => ui.explorer.cursor,
            Projects => ui.projects.selected.unwrap_or_default(),
            Picker => ui.picker.as_ref().unwrap().index(),
            Settings => ui.settings.as_ref().unwrap().row,
            Notices => ui.notices.active_row(),
            Git => ui.git_picker.as_ref().unwrap().selected,
            Run | Share => ui.runs.menu().1,
            _ => 0,
        };
        let m = &mut ui.menu_motion;
        if m.kind != Some(kind) || !ui.motion.enabled {
            *m = Self {
                kind: Some(kind),
                row: row as f32,
                rise: if ui.motion.enabled
                    && !matches!(
                        kind,
                        Files | Search | Edit | Handoff | Diff | Git | Trust | Share
                    ) {
                    6.
                } else {
                    0.
                },
            };
        }
        let mut active = false;
        for (v, target, epsilon) in [
            (&mut m.row, row as f32, 0.008),
            (&mut m.rise, 0., 0.4),
        ] {
            *v = super::motion::damp(*v, target, 32., dt);
            if (*v - target).abs() < epsilon {
                *v = target;
            } else {
                active = true;
            }
        }
        active
    }
    pub fn offset(&self, index: usize, slot: usize, visible: usize, step: f32) -> f32 {
        if self.kind.is_none() {
            return 0.;
        }
        let pos = slot as f32;
        ((pos + self.row - index as f32).clamp(0., visible.saturating_sub(1) as f32) - pos) * step
    }

}

/// The caller reserves FOOTER inside its own content bounds. Keep each
/// key/action pair intact when a narrow panel only fits one of them.
pub(super) fn footer(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    bounds: [f32; 3],
) {
    let Some(kind) = Menu::current(ui) else {
        return;
    };
    footer_with(layer, atlas, ui, hits, bounds, kind.common(ui))
}
pub(super) fn footer_with(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    [x, bottom, width]: [f32; 3],
    common: Shortcuts,
) {
    let Some(kind) = Menu::current(ui) else {
        return;
    };
    let inset = if width < 300. { 12. } else { 16. };
    let right = x + width - inset;
    let mid = bottom - FOOTER / 2. - 3.;
    let y = super::cockpit::text_y_centered(mid - 10., 20., 11.);
    let help = (!kind.more(ui).is_empty()).then(|| {
        let label = if kind.typing() {
            super::i18n::t("F1 更多", "F1 More")
        } else {
            super::i18n::t("H 更多", "H More")
        };
        (label, atlas.measure_text_width(label, 11., false))
    });
    let end = right - help.map_or(0., |(_, w)| w + 16.);
    let mut left = x + inset;
    for &(key, action) in common {
        let key_lbl = super::i18n::tr(key);
        let act_lbl = super::i18n::tr(action);
        let kw = atlas.measure_text_width(key_lbl, 10.5, false) + 10.;
        let aw = atlas.measure_text_width(act_lbl, 11., false);
        if left + kw + 5. + aw > end {
            break;
        }
        layer.push_rounded_rect(
            left,
            mid - 8.5,
            kw,
            17.,
            4.,
            rgba_hex(BG_L3, 0.72),
            0.75,
            rgba_hex(BORDER_SUBTLE, 0.9),
        );
        layer.push_text(
            atlas,
            key_lbl,
            left + 5.,
            super::cockpit::text_y_centered(mid - 8.5, 17., 10.5),
            10.5,
            TEXT_PRIMARY,
            0.9,
            false,
            false,
            None,
        );
        layer.push_text(
            atlas,
            act_lbl,
            left + kw + 5.,
            y,
            11.,
            TEXT_SECONDARY,
            0.88,
            false,
            false,
            None,
        );
        left += kw + 5. + aw + 14.;
    }
    if let Some((label, w)) = help {
        let rect = [left - 7., mid - 13., w + 14., 26.];
        let hovered = super::cockpit::point_in_rect(ui.hover_pos, rect);
        layer.push_text(
            atlas,
            label,
            left,
            y,
            11.,
            if hovered {
                TEXT_PRIMARY
            } else {
                TEXT_SECONDARY
            },
            1.,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect,
            target: HitTarget::MenuHelp,
        });
    }
}

/// Draw last so a popover can extend outside a short panel or the sidebar.
pub(super) fn render(
    layout: &nlsh_layout::LayoutTree,
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
) {
    let Some(kind) = ui.menu_help.filter(|kind| Some(*kind) == Menu::current(ui)) else {
        return;
    };
    let Some(anchor) = hits
        .iter()
        .rev()
        .find(|h| matches!(h.target, HitTarget::MenuHelp))
        .map(|h| h.rect)
    else {
        return;
    };
    let rows = kind.actions(ui, layout);
    let layer = draw.add_layer(None);
    hits.clear();
    layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.30));
    let w = (ui.width - 16.).clamp(180., 284.);
    let gap = ((ui.height - 64.) / rows.len().max(1) as f32).clamp(18., 28.);
    let h = rows.len() as f32 * gap + 52.;
    let left = (anchor[0] + (anchor[2] - w) * 0.5).clamp(8., (ui.width - w - 8.).max(8.));
    let top = (anchor[1] - h - 4.).clamp(6., (ui.height - h - 6.).max(6.));
    layer.push_drop_shadow(left, top, w, h, 11., 24., 10., rgba_hex(0, 0.56));
    layer.push_gradient_rect(
        left,
        top,
        w,
        h,
        11.,
        rgba_hex(BG_L3, 0.99),
        rgba_hex(BG_L2, 0.99),
        1.,
        rgba_hex(BORDER_STRONG, 0.95),
        0.08,
    );
    for (i, &(key, action)) in rows.iter().enumerate() {
        let y = top + 14. + gap * i as f32;
        if kind == Projects {
            let rect = [left + 6., y - 5., w - 12., 27.];
            if super::cockpit::point_in_rect(ui.hover_pos, rect) {
                layer.push_rounded_rect(
                    rect[0],
                    rect[1],
                    rect[2],
                    rect[3],
                    6.,
                    rgba_hex(BG_HOVER, 0.85),
                    0.,
                    [0.; 4],
                );
            }
            hits.push(HitRegion {
                rect,
                target: HitTarget::ProjectEdit(key),
            });
        }
        let act_lbl = super::i18n::tr(action);
        let kw = atlas.measure_text_width(key, 10.5, true) + 10.;
        layer.push_rounded_rect(
            left + 14.,
            y - 1.5,
            kw,
            18.,
            4.,
            rgba_hex(BG_L2, 0.95),
            0.75,
            rgba_hex(BORDER_SUBTLE, 0.95),
        );
        layer.push_text(
            atlas,
            key,
            left + 19.,
            super::cockpit::text_y_centered(y - 1.5, 18., 10.5),
            10.5,
            ACCENT_PRIMARY,
            1.,
            true,
            false,
            None,
        );
        layer.push_text(
            atlas,
            act_lbl,
            left + 104.,
            y,
            12.,
            TEXT_PRIMARY,
            1.,
            false,
            false,
            Some(w - 114.),
        );
    }
    let esc_w = atlas.measure_text_width("Esc", 10.5, false) + 10.;
    let fy = top + h - 29.;
    layer.push_rounded_rect(left + 14., fy, esc_w, 17., 4., rgba_hex(BG_L2, 0.95), 0.75, rgba_hex(BORDER_SUBTLE, 0.95));
    layer.push_text(atlas, "Esc", left + 19., super::cockpit::text_y_centered(fy, 17., 10.5), 10.5, TEXT_PRIMARY, 0.92, false, false, None);
    layer.push_text(
        atlas,
        super::i18n::t("返回", "Back"),
        left + 14. + esc_w + 6.,
        super::cockpit::text_y_centered(fy, 17., 11.),
        11.,
        TEXT_SECONDARY,
        1.,
        false,
        false,
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_keys_keep_navigation_and_text_input() {
        let ui = UiState::default();
        let h = Key::Character("h".into());
        let upper = Key::Character("H".into());
        for menu in [Settings, Picker, Files] {
            assert!(!menu.help_key(&ui, &h, ModifiersState::empty()));
            assert!(menu.help_key(&ui, &upper, ModifiersState::SHIFT));
        }
        for menu in [Launch, Edit, Handoff, Git, Search] {
            assert!(!menu.help_key(&ui, &upper, ModifiersState::SHIFT));
            assert!(menu.help_key(&ui, &Key::Named(NamedKey::F1), ModifiersState::empty()));
        }
    }
    #[test]
    fn help_stays_with_shortcuts_when_panel_grows() {
        let mut ui = UiState::default();
        ui.agent_menu_open = true;
        let mut atlas = GlyphAtlas::new(13.5);
        let mut help_rect = |width| {
            let mut hits = Vec::new();
            footer(
                &mut DrawLayer::default(),
                &mut atlas,
                &ui,
                &mut hits,
                [40., 300., width],
            );
            hits.into_iter()
                .find(|h| matches!(h.target, HitTarget::MenuHelp))
                .unwrap()
                .rect
        };
        assert_eq!(help_rect(360.), help_rect(660.));
        let [x, _, w, _] = help_rect(180.);
        assert!(x >= 40. && x + w <= 220.);
    }
    #[test]
    fn shortcuts_match_available_actions() {
        let mut ui = UiState::default();
        let layout = nlsh_layout::LayoutTree::new();
        ui.projects.selected = Some(0);
        ui.projects.entries.push(("桌面".into(), 1, false));
        let accepts = |c: &str| {
            Projects.help_action(
                &ui,
                &layout,
                &Key::Character(c.into()),
                ModifiersState::empty(),
            )
        };
        assert!(!accepts("r"));
        assert!(accepts("n"));
        assert!(!accepts("x"));
        assert!(!Notices.more(&ui).is_empty());
        assert!(!Notices.help_key(&ui, &Key::Character("h".into()), ModifiersState::empty()));
        assert!(Notices.help_key(&ui, &Key::Character("H".into()), ModifiersState::SHIFT));
        assert!(Notices.help_action(&ui, &layout, &Key::Character("g".into()), ModifiersState::empty()));
        assert!(Notices.help_action(&ui, &layout, &Key::Character("G".into()), ModifiersState::SHIFT));
        assert!(Notices.help_action(&ui, &layout, &Key::Character("d".into()), ModifiersState::CONTROL));
        assert!(Share.more(&ui).is_empty());
        assert_eq!(Run.actions(&ui, &layout), &[("b", "切换底部停靠")]);
        assert!(Trust.more(&ui).is_empty());
        ui.git_picker = Some(Default::default());
        assert!(Git.more(&ui).is_empty());
        assert!(!Git.help_key(&ui, &Key::Named(NamedKey::F1), ModifiersState::empty()));
    }
    #[test]
    fn row_moves_then_settles() {
        let mut ui = UiState::default();
        ui.agent_menu_open = true;
        ui.motion.enabled = true;
        Motion::tick(&mut ui, 0.016);
        ui.agent_index = 1;
        assert!(Motion::tick(&mut ui, 0.016));
        assert!((-36.0..0.).contains(&ui.menu_motion.offset(1, 1, 6, 36.)));
        for _ in 0..20 {
            Motion::tick(&mut ui, 0.016);
        }
        assert!(!Motion::tick(&mut ui, 0.016));
        assert_eq!(ui.menu_motion.offset(1, 1, 6, 36.), 0.);
        ui.motion.enabled = false;
        ui.agent_index = 3;
        assert!(!Motion::tick(&mut ui, 0.016));
        assert_eq!(ui.menu_motion.offset(3, 3, 6, 36.), 0.);
    }
}
