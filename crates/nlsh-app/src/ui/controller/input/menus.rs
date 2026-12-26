use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn open_settings(&mut self) {
        self.ui.agent_menu_open = false;
        self.ui.help_overlay_open = false;
        self.ui.ime_preedit = None;
        let mut editor=settings::Editor::new(&self.appearance,&self.atlas);
        editor.model_locked=self.model_override;
        editor.model_default=if let Some(port)=self.model_base.inference_port{
            format!("localhost:{port}")
        }else if let Some(path)=&self.model_base.model_path{
            if path.is_file(){path.file_name().unwrap_or_default().to_string_lossy().into_owned()}else{"未找到模型".into()}
        }else{"已禁用".into()};
        if self.model_override {editor.model_default.push_str(" · 启动参数");}
        if self.model_failed {editor.error=Some("模型加载失败");}
        self.ui.settings=Some(editor);
    }

    pub(in crate::ui::controller) fn adjust_settings(&mut self, action: usize) {
        let Some(mut editor) = self.ui.settings.take() else { return };
        match action {
            0..=15 => editor.step(action/2, if action%2 == 0 { -1 } else { 1 }),
            16 => editor.draft = settings::Appearance::default(),
            17 => {
                editor.before.apply(&mut self.atlas, &mut self.ui);
                return;
            }
            18 => match editor.draft.save(&settings::path()) {
                Ok(()) => {
                    let changed=editor.draft.model_enabled!=self.appearance.model_enabled || editor.draft.model_path!=self.appearance.model_path;
                    self.appearance = editor.draft;
                    if !self.model_override && (changed || self.model_failed) { self.switch_model(); }
                    if !self.appearance.collect_feedback { self.feedback.cancel(); }
                    self.show_toast(crate::ui::i18n::t("已保存", "Saved"), 0x34D399);
                    return;
                }
                Err(err) => {
                    tracing::warn!("保存外观配置失败 {err}");
                    editor.error = Some("配置保存失败");
                }
            },
            _ => {}
        }
        editor.draft.apply(&mut self.atlas, &mut self.ui);
        self.ui.settings = Some(editor);
    }

    pub(in crate::ui::controller) fn settings_key(&mut self, key: &Key, repeat: bool) {
        let Some(editor) = &mut self.ui.settings else { return };
        if self.mods==ModifiersState::CONTROL && matches!(key,Key::Character(c) if c.eq_ignore_ascii_case("v")) {
            if editor.row == settings::MODEL_ROW && !editor.model_locked && !repeat {
                let path=nlsh_core::config::expand_tilde(Path::new(clipboard_paste().unwrap_or_default().trim()));
                if path.is_absolute() && path.extension().is_some_and(|s|s.eq_ignore_ascii_case("gguf")) && path.is_file(){
                    editor.draft.model_enabled=true;
                    editor.draft.model_path=Some(path);
                    editor.error=None;
                }else{editor.error=Some("请粘贴有效的 GGUF 文件路径");}
            }
            return;
        }
        let action = editor.row * 2;
        match key {
            Key::Named(NamedKey::Enter) if !repeat => self.adjust_settings(18),
            Key::Named(NamedKey::Escape) => self.adjust_settings(17),
            Key::Named(NamedKey::ArrowLeft) => self.adjust_settings(action),
            Key::Named(NamedKey::ArrowRight) => self.adjust_settings(action+1),
            Key::Named(NamedKey::ArrowDown | NamedKey::Tab) => editor.row = (editor.row + 1) % settings::ROW_COUNT,
            Key::Named(NamedKey::ArrowUp) => editor.row = (editor.row + settings::ROW_COUNT - 1) % settings::ROW_COUNT,
            Key::Character(c) => match c.to_ascii_lowercase().as_str() {
                "j" => editor.row = (editor.row + 1) % settings::ROW_COUNT,
                "k" => editor.row = (editor.row + settings::ROW_COUNT - 1) % settings::ROW_COUNT,
                "h" => self.adjust_settings(action),
                "l" => self.adjust_settings(action+1),
                _ => {}
            },
            _ => {}
        }
    }

    pub(in crate::ui::controller) fn scale_terminal_font(&mut self, delta: f32) {
        let next = (self.atlas.mono_font_size + delta).clamp(10.0, 24.0);
        self.atlas.set_font_size(next);
        let msg = if crate::ui::i18n::is_en() {
            format!("Font {:.1}px", self.atlas.mono_font_size)
        } else {
            format!("字号 {:.1}px", self.atlas.mono_font_size)
        };
        self.show_toast(&msg, 0x58A6FF);
    }

    pub(in crate::ui::controller) fn reset_terminal_font(&mut self) {
        self.atlas.set_font_size(self.appearance.size);
        let msg = if crate::ui::i18n::is_en() {
            format!("Font reset ({:.1}px)", self.appearance.size)
        } else {
            format!("字号已重置 ({:.1}px)", self.appearance.size)
        };
        self.show_toast(&msg, 0x58A6FF);
    }

    pub(in crate::ui::controller) fn choose_pane(&mut self, id: PaneId) {
        self.ui.picker = None;
        let reveal = self.layout.hidden.contains(&id).then(|| self.layout.clone());
        if self.panes.contains_key(&id)
            && self.layout.apply_ui(id, UiOp::Focus, None, None, None, None).is_ok()
        {
            if self.ui.explorer.active { self.ui.explorer.close(); }
            if let Some(before) = reveal {
                self.layout.commit_layout(&before, "调出面板");
            }
            self.activate_terminal();
            self.ui.selection = None;
        }
    }

    pub(in crate::ui::controller) fn jump_notice(&mut self, pane: PaneId) {
        self.ui.explorer.close();
        self.ui.notices.open = false;
        self.ui.git_picker = None;
        self.ui.agent_menu_open = false;
        self.ui.help_overlay_open = false;
        if let Some(name) = self.project_for(pane) {
            if let Err(e) = self.switch_to(&name) {
                self.show_toast(&e.to_string(), 0xDB6D28);
                return;
            }
        }
        self.ui.notices.read(pane);
        self.choose_pane(pane);
    }

    pub(in crate::ui::controller) fn notice_key(&mut self, key: &Key, alt: bool, shift: bool, repeat: bool) -> bool {
        if alt && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("n")) {
            if repeat { return true; }
            if shift {
                if let Some(id) = self.ui.notices.next() {
                    self.jump_notice(id);
                } else if self.ui.inline_banner.is_none() {
                    self.show_toast(crate::ui::i18n::t("无未读", "No unread"), 0x9BA4B5);
                }
            } else {
                self.ui.picker = None;
                self.ui.git_picker = None;
                self.ui.ime_preedit = None;
                self.ui.agent_menu_open = false;
                self.ui.help_overlay_open = false;
                self.ui.notices.toggle();
            }
            return true;
        }
        let center = &mut self.ui.notices;
        if !center.open { return false; }
        match key {
            Key::Named(NamedKey::Escape) => center.open = false,
            Key::Named(NamedKey::ArrowUp) => center.step(-1),
            Key::Named(NamedKey::ArrowDown) => center.step(1),
            Key::Named(NamedKey::Enter) => {
                if let Some(pane) = center.items.get(center.selected).map(|n| n.pane) {
                    self.jump_notice(pane);
                }
            }
            Key::Character(c) if c == "j" => center.step(1),
            Key::Character(c) if c == "k" => center.step(-1),
            Key::Character(c) if c.eq_ignore_ascii_case("m") && !repeat => center.muted = !center.muted,
            Key::Character(c) if c.eq_ignore_ascii_case("a") => center.read_all(),
            _ => {}
        }
        true
    }
}
