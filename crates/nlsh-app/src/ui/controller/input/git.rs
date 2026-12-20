use crate::ui::controller::*;
use crate::ui::sidebar::git;

impl CockpitApp {
    pub(in crate::ui::controller) fn open_git(&mut self) {
        self.ui.help_overlay_open = false;
        self.ui.agent_menu_open = false;
        self.ui.ime_preedit = None;
        self.ui.picker = None;
        let mut picker = git::Picker::default();
        picker.filter(self.ui.shell_sidebar.git.as_ref());
        self.ui.git_picker = Some(picker);
        self.refresh_sidebar_if_needed(true);
    }

    pub(in crate::ui::controller) fn refresh_diff(&mut self) {
        let Some(p) = &mut self.ui.git_picker else { return };
        let target = p.target(self.ui.shell_sidebar.git.as_ref());
        if target != p.preview {
            p.preview = target.clone();
            p.scroll = 0;
            p.lines.clear();
            self.diff_dirty = true;
        }
        let Some(target) = target else { return };
        if self.diff_pending || !self.diff_dirty { return; }
        let Some(rt) = &self.rt else { return };
        self.diff_pending = true;
        self.diff_dirty = false;
        let tx = self.async_tx.clone();
        let wake = self.wake_cb.clone();
        rt.spawn_blocking(move || {
            let lines = git::diff(&target);
            let _ = tx.send(AsyncResult::Diff(target, lines));
            wake();
        });
    }

    pub(in crate::ui::controller) fn toggle_stage(&mut self) {
        if self.ui.git_busy || self.registry.get(self.layout.focused)
            .is_none_or(|r| r.cwd != self.ui.shell_sidebar.cwd) { return; }
        let Some(p) = &mut self.ui.git_picker else { return };
        let Some(target) = p.target(self.ui.shell_sidebar.git.as_ref()) else { return };
        let Some(rt) = &self.rt else { return };
        p.error = None;
        self.stage_pending = true;
        self.ui.git_busy = true;
        let tx = self.async_tx.clone();
        let wake = self.wake_cb.clone();
        rt.spawn_blocking(move || {
            let result = git::toggle(&target);
            let _ = tx.send(AsyncResult::Stage(result));
            wake();
        });
    }

    pub(in crate::ui::controller) fn git_key(&mut self, key: &Key, alt: bool, repeat: bool) -> bool {
        if alt && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("g")) {
            if !repeat && self.ui.git_picker.take().is_none() { self.open_git(); }
            return true;
        }
        let Some(p) = &mut self.ui.git_picker else { return false };
        let ctrl = self.mods.control_key();
        match key {
            Key::Named(NamedKey::Escape) if p.full => p.full = false,
            Key::Named(NamedKey::Escape) => self.ui.git_picker = None,
            Key::Named(NamedKey::Enter) if !repeat && !p.indices.is_empty() => p.full = !p.full,
            Key::Named(NamedKey::PageDown) => p.pan(16, self.ui.height, self.ui.git_busy),
            Key::Named(NamedKey::PageUp) => p.pan(-16, self.ui.height, self.ui.git_busy),
            Key::Named(NamedKey::ArrowUp) if p.full => p.pan(-1, self.ui.height, self.ui.git_busy),
            Key::Named(NamedKey::ArrowDown) if p.full => p.pan(1, self.ui.height, self.ui.git_busy),
            Key::Named(NamedKey::ArrowUp) => p.step(-1),
            Key::Named(NamedKey::ArrowDown) => p.step(1),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("n") => p.step(1),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("p") => p.step(-1),
            Key::Character(c) if p.full && c == "j" => p.pan(1, self.ui.height, self.ui.git_busy),
            Key::Character(c) if p.full && c == "k" => p.pan(-1, self.ui.height, self.ui.git_busy),
            _ if p.full => {}
            Key::Named(NamedKey::Space) if !repeat => self.toggle_stage(),
            Key::Character(c) if c == " " => { if !repeat { self.toggle_stage(); } }
            Key::Named(NamedKey::Backspace) => {
                p.query.pop();
                p.filter(self.ui.shell_sidebar.git.as_ref());
            }
            Key::Character(c) if !ctrl && !alt => {
                p.query.push_str(c);
                p.filter(self.ui.shell_sidebar.git.as_ref());
            }
            _ => {}
        }
        true
    }
}
