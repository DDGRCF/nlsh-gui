use super::*;
use crate::ui::palette::{Command as Item, Palette};

fn index(root: PathBuf, hide: bool) -> Vec<PathBuf> {
    let mut pending = VecDeque::from([root]);
    let mut paths = Vec::new();
    let mut budget = 30000;
    while let Some(dir) = pending.pop_front() {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for f in rd.flatten() {
            if budget == 0 {
                return paths;
            }
            budget -= 1;
            let name = f.file_name();
            let name = name.to_string_lossy();
            if (hide && name.starts_with('.')) || name == ".git" {
                continue;
            }
            let Ok(t) = f.file_type() else { continue };
            if t.is_dir() {
                if !matches!(name.as_ref(), "target" | "node_modules" | "__pycache__") {
                    pending.push_back(f.path());
                }
            } else if t.is_file() {
                paths.push(f.path());
            }
        }
    }
    paths.sort();
    paths
}
impl CockpitApp {
    pub(super) fn open_palette(&mut self, files: bool) {
        let root = files.then(|| {
            self.ui
                .shell_sidebar
                .git
                .as_ref()
                .map(|g| g.root.clone())
                .unwrap_or_else(|| self.sidebar_cwd().into())
        });
        let p = Palette::new(root.clone());
        self.ui.ime_preedit = None;
        self.ui.menu_help = None;
        if let Some(root) = root {
            let Some(rt) = &self.rt else { return };
            let tx = self.async_tx.clone();
            let wake = self.wake_cb.clone();
            let id = p.id;
            let hide = self.ui.explorer.hide_dotfiles;
            rt.spawn_blocking(move || {
                let _ = tx.send(AsyncResult::Index(id, index(root, hide)));
                wake();
            });
        }
        self.ui.palette = Some(p);
    }
    pub(super) fn close_palette(&mut self) {
        self.ui.palette = None;
        self.ui.ime_preedit = None;
    }
    pub(super) fn palette_key(&mut self, key: &Key, repeat: bool) {
        let Some(p) = &mut self.ui.palette else {
            return;
        };
        let ctrl = self.mods == ModifiersState::CONTROL;
        match key {
            Key::Character(c) if self.mods == ModifiersState::ALT && c == "o" && p.is_hosts => {
                self.close_palette()
            }
            Key::Named(NamedKey::Escape) if p.session_host.is_some() => self.choose_host(),
            Key::Named(NamedKey::Tab) if p.is_hosts && !repeat => {
                if let Some(Item::Connect(dest)) = p.selected(p.cursor) {
                    self.list_remote_sessions(dest.split('/').next().unwrap_or("").to_string());
                }
            }
            Key::Named(NamedKey::Escape) => self.close_palette(),
            Key::Named(NamedKey::Space) if self.mods.alt_key() => self.close_palette(),
            Key::Named(NamedKey::ArrowUp) => p.step(-1),
            Key::Named(NamedKey::ArrowDown) => p.step(1),
            Key::Named(NamedKey::Backspace) => p.backspace(),
            Key::Named(NamedKey::Enter) if !repeat && self.mods.is_empty() => {
                let i = p.cursor;
                self.palette_choose(i);
            }
            Key::Named(NamedKey::Space) => p.type_text(" "),
            Key::Character(c) if ctrl && c == "n" => p.step(1),
            Key::Character(c) if ctrl && c == "p" => p.step(-1),
            Key::Character(c) if self.mods.is_empty() || self.mods == ModifiersState::SHIFT => {
                p.type_text(c)
            }
            _ => {}
        }
    }
    pub(super) fn palette_choose(&mut self, i: usize) {
        let Some(item) = self.ui.palette.as_ref().and_then(|p| p.selected(i)) else {
            return;
        };
        self.close_palette();
        match item {
            Item::Hosts => self.choose_host(),
            Item::Connect(dest) => self.connect_host(dest, false),
            Item::Attach(dest) => self.connect_host(dest, true),
            Item::Settings => self.open_settings(),
            Item::Model => {
                self.open_settings();
                if let Some(e) = &mut self.ui.settings {
                    e.row = settings::MODEL_ROW;
                }
            }
            Item::Launch => self.toggle_launcher(),
            Item::Projects => self.project_menu(),
            Item::Picker => self.apply_view_op(UiOp::Picker),
            Item::Files => self.apply_view_op(UiOp::Files),
            Item::Git => self.apply_view_op(UiOp::Git),
            Item::Notices => self.apply_view_op(UiOp::Notices),
            Item::Run => self.run_action(runner::Action::Open),
            Item::Zoom => self.toggle_zoom(),
            Item::Float => self.toggle_float(self.layout.focused),
            Item::Undo => self.navigate_layout(false),
            Item::Redo => self.navigate_layout(true),
            Item::Open(path) => self.select_file(path, false),
        }
    }
}
