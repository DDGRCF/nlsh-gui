use super::{Key, ModifiersState as Mods, NamedKey};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Surface {
    Workspace,
    Remote,
    Palette,
    Help,
    Launcher,
    Settings,
    Editor,
    Project,
    Explorer,
    Git,
    Notices,
    Picker,
}

fn letter(key: &Key, letters: &str) -> bool {
    matches!(key, Key::Character(c) if c.len()==1 && letters.contains(&c.to_ascii_lowercase()))
}

pub(super) fn help(key: &Key, mods: Mods) -> bool {
    (mods.is_empty() && matches!(key, Key::Named(NamedKey::F1)))
        || (mods == Mods::ALT && letter(key, "/?"))
        || (mods == Mods::ALT | Mods::SHIFT && letter(key, "?"))
}

// Disallow falling through to a bare letter command on a different surface.
pub(super) fn accepts(surface: Surface, key: &Key, mods: Mods) -> bool {
    use Surface::*;
    if mods.is_empty() {
        return true;
    }
    if mods == Mods::SHIFT {
        return matches!(surface, Workspace | Editor | Explorer | Git | Launcher);
    }
    if mods == Mods::CONTROL {
        return match surface {
            Workspace => true,
            Settings => letter(key, "v"),
            Launcher => letter(key, "np") || matches!(key, Key::Named(NamedKey::Enter)),
            Editor => letter(key, "av") || matches!(key, Key::Named(NamedKey::Enter)),
            Explorer => letter(key, "anpf") || matches!(key, Key::Named(NamedKey::Enter)),
            Git => letter(key, "np"),
            _ => false,
        };
    }
    if mods == Mods::CONTROL | Mods::SHIFT {
        return surface == Workspace || (surface == Launcher && letter(key, "a"));
    }
    if mods == Mods::ALT | Mods::SHIFT {
        return match surface {
            Workspace => letter(key, "dnwflurhjk?"),
            Project => letter(key, "w"),
            Notices => letter(key, "n"),
            Help => help(key, mods),
            _ => false,
        };
    }
    if mods != Mods::ALT {
        return false;
    }
    match surface {
        Workspace => true,
        Launcher => letter(key, "at"),
        Project => letter(key, "w"),
        Notices => letter(key, "n"),
        Picker => letter(key, "p"),
        Explorer => letter(key, "egpnbwhjkl123456789") || matches!(key, Key::Named(NamedKey::Space)),
        Git => letter(key, "g"),
        Help => help(key, mods),
        Settings | Editor | Palette | Remote => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{Surface::*, *};
    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }
    #[test]
    fn shortcuts_do_not_fall_through() {
        for surface in [
            Project, Launcher, Notices, Picker, Settings, Git, Editor, Explorer, Palette, Remote,
        ] {
            assert!(!accepts(surface, &ch("w"), Mods::CONTROL | Mods::SHIFT));
            assert!(!accepts(surface, &ch("d"), Mods::ALT | Mods::SHIFT));
            assert!(!accepts(
                surface,
                &Key::Named(NamedKey::Space),
                Mods::CONTROL
            ));
        }
        for c in ["H", "J", "K", "L"] {
            assert!(accepts(Workspace, &ch(c), Mods::ALT | Mods::SHIFT));
            assert!(!accepts(Launcher, &ch(c), Mods::ALT | Mods::SHIFT));
        }
        for c in ["h", "j", "k", "l", "1", "9"] {
            assert!(accepts(Explorer, &ch(c), Mods::ALT));
            assert!(!accepts(Explorer, &ch(c), Mods::ALT | Mods::SHIFT));
        }
        assert!(accepts(Launcher, &ch("H"), Mods::SHIFT));
        assert!(accepts(Launcher, &ch("n"), Mods::CONTROL));
        assert!(!accepts(Project, &ch("n"), Mods::ALT));
        assert!(!accepts(Picker, &ch("f"), Mods::CONTROL));
        assert!(!accepts(Notices, &ch("a"), Mods::ALT));
        assert!(accepts(Git, &ch("n"), Mods::CONTROL));
        assert!(accepts(Editor, &Key::Named(NamedKey::Enter), Mods::CONTROL));
    }
    #[test]
    fn extra_modifiers_are_not_global_commands() {
        for c in ["d", "w", "a", "p", "g", "n", "l", ","] {
            assert!(!accepts(Workspace, &ch(c), Mods::ALT | Mods::CONTROL));
            assert!(!accepts(
                Workspace,
                &ch(c),
                Mods::ALT | Mods::CONTROL | Mods::SHIFT
            ));
            assert!(!accepts(Workspace, &ch(c), Mods::SUPER));
        }
        assert!(help(&ch("?"), Mods::ALT | Mods::SHIFT));
        assert!(!help(&Key::Named(NamedKey::F1), Mods::SHIFT));
    }
}

use super::{AgentKind, CockpitApp, Dir, FocusTarget, PathBuf, SpawnLayout, UiOp};
impl CockpitApp {
    pub(super) fn split_shell(&mut self, dir: Option<Dir>) {
        self.split_shell_at(self.layout.focused, dir);
    }

    pub(super) fn split_shell_at(&mut self, id: super::PaneId, dir: Option<Dir>) {
        let cwd = self
            .registry
            .get(id)
            .map(|r| PathBuf::from(&r.cwd))
            .unwrap_or_else(|| self.cwd.clone());
        if let Err(err) = self.spawn_pane_with(
            SpawnLayout::Split,
            dir,
            None,
            dir.map(|_| id),
            AgentKind::Shell,
            &cwd,
            "",
        ) {
            self.show_toast(&format!("新建终端失败 {err}"), 0xF85149);
        } else {
            self.activate_terminal();
        }
    }
    pub(super) fn surface(&self) -> Surface {
        use Surface::*;
        let ui = &self.ui;
        if self.remote.is_some(){Remote} else if ui.palette.is_some(){Palette} else if ui.help_overlay_open {
            Help
        } else if ui.settings.is_some() || ui.run_focused() {
            Settings
        } else if ui.projects.editor.is_some() {
            Editor
        } else if ui.agent_menu_open {
            Launcher
        } else if ui.projects.selected.is_some() {
            Project
        } else if ui.explorer.active {
            Explorer
        } else if ui.notices.open {
            Notices
        } else if ui.git_picker.is_some() {
            Git
        } else if ui.picker.is_some() {
            Picker
        } else {
            Workspace
        }
    }

    pub(super) fn pane_direction_key(&mut self, key: &Key, repeat: bool) -> bool {
        let moving = self.mods == (Mods::ALT | Mods::SHIFT);
        if !moving && self.mods != Mods::ALT {
            return false;
        }
        let dir = match key {
            _ if letter(key, "h") => Dir::Left,
            _ if letter(key, "j") => Dir::Down,
            _ if letter(key, "k") => Dir::Up,
            _ if letter(key, "l") => Dir::Right,
            _ => return false,
        };
        if moving {
            if !repeat
                && self.reorder.is_none()
                && matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_))
            {
                crate::ui::reorder::move_focused(&mut self.layout, dir);
            }
        } else if self.layout.focus_direction(dir).is_some() {
            self.activate_terminal();
        }
        true
    }

    pub(super) fn toggle_zoom(&mut self) {
        let op = if self.layout.zoomed.is_some() {
            UiOp::Unzoom
        } else {
            UiOp::Zoom
        };
        let before = self.layout.clone();
        if self
            .layout
            .apply_ui(self.layout.focused, op, None, None, None, None)
            .is_ok()
        {
            self.layout.commit_layout(&before, "最大化切换");
        }
    }
}

use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Prefix {
    Alt,
    AltShift,
    CtrlShift,
}
impl Prefix {
    pub(crate) fn text(self, narrow: bool) -> &'static str {
        match (self,narrow) {
            (Self::Alt,true)=>"Alt   hjkl 聚焦   0 默认布局   m 锁键",
            (Self::Alt,false)=>"Alt    hjkl 聚焦    ,/. 布局    0 默认    m 锁键    a 新建    p 面板    w 工程    e 目录    g Git    r 运行    n 通知    z 放大    u 撤销    / 更多",
            (Self::AltShift,true)=>"Alt Shift   hjkl 移动面板   u 重做",
            (Self::AltShift,false)=>"Alt Shift    hjkl 移动面板    f 分支    w 收起工程    n 未读通知    u 重做    d 转后台",
            (Self::CtrlShift,true)=>"Ctrl Shift   n 新建   d 右分   e 下分",
            (Self::CtrlShift,false)=>"Ctrl Shift    n 新建    d 右分    e 下分    w 关闭    c 复制    v 粘贴    a 新建 Agent",
        }
    }
}
#[derive(Default, Clone, Debug)]
pub(crate) struct Hints {
    pending: Option<(Prefix, Instant)>,
    pub(crate) visible: Option<Prefix>,
    pub(crate) opacity: f32,
    last: Option<Instant>,
}
impl Hints {
    fn tick(&mut self, prefix: Option<Prefix>, now: Instant, animate: bool) -> Option<Instant> {
        if self.pending.map(|p| p.0) != prefix {
            self.pending = prefix.map(|p| (p, now + Duration::from_millis(320)));
        }
        let ready = self.pending.filter(|(_, due)| now >= *due).map(|p| p.0);
        let delta = self
            .last
            .replace(now)
            .map_or(0., |t| now.duration_since(t).as_secs_f32().min(0.025));
        if self.visible.is_none() {
            self.visible = ready;
        }
        if self.visible != ready {
            self.opacity = if animate {
                (self.opacity - delta / 0.12).max(0.)
            } else {
                0.
            };
            if self.opacity == 0. {
                self.visible = ready;
            }
        }
        if self.visible.is_some() && self.visible == ready {
            self.opacity = if animate {
                (self.opacity + delta / 0.16).min(1.)
            } else {
                1.
            };
        }
        if self.visible.is_some() && (self.visible != ready || self.opacity < 1.) {
            Some(now + Duration::from_millis(16))
        } else {
            self.pending.map(|p| p.1).filter(|due| *due > now)
        }
    }
}
impl CockpitApp {
    pub(super) fn tick_hints(&mut self) -> Option<Instant> {
        let enabled = self.ui.window_focused
            && self.surface() == Surface::Workspace
            && matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_))
            && !self.ui.locked_panes.contains(&self.layout.focused)
            && self.ui.ime_preedit.is_none()
            && self.ui.inline_banner.is_none();
        let prefix = match self.mods {
            Mods::ALT => Some(Prefix::Alt),
            mods if mods == (Mods::ALT | Mods::SHIFT) => Some(Prefix::AltShift),
            mods if mods == (Mods::CONTROL | Mods::SHIFT) => Some(Prefix::CtrlShift),
            _ => None,
        };
        let hints = &mut self.ui.hints;
        let before = (hints.visible, hints.opacity);
        let due = if enabled {
            hints.tick(prefix, Instant::now(), self.ui.motion.enabled)
        } else {
            *hints = Hints::default();
            None
        };
        if before != (hints.visible, hints.opacity) {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        due
    }
}

#[test]
fn delayed_hints_stay_quiet_and_cancel() {
    let mut hints = Hints::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let alt = Some(Prefix::Alt);
    assert_eq!(hints.tick(alt, start, true), Some(at(320)));
    assert_eq!(hints.tick(None, at(200), true), None);
    assert_eq!(hints.visible, None);
    hints.tick(alt, at(300), true);
    hints.tick(alt, at(619), true);
    assert_eq!(hints.visible, None);
    for i in 0..15 {
        hints.tick(alt, at(620 + i * 16), true);
    }
    assert_eq!(hints.tick(alt, at(900), true), None);
    assert_eq!(hints.opacity, 1.);
    for i in 0..12 {
        hints.tick(None, at(940 + i * 16), true);
    }
    assert_eq!(hints.visible, None);
    assert_eq!(hints.opacity, 0.);
}
