use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn clarify_pane(&mut self, text: &str) {
        self.apply_view_op(UiOp::Picker);
        if let Some(picker) = &mut self.ui.picker {
            picker.narrow(text, &self.registry);
        }
    }

    pub(in crate::ui::controller) fn picker_key(&mut self, key: &Key, alt: bool, repeat: bool) -> bool {
        if alt && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("p")) {
            if !repeat {
                self.ui.ime_preedit = None;
                if self.ui.picker.take().is_none() {
                    self.apply_view_op(UiOp::Picker);
                }
            }
            return true;
        }
        let Some(picker) = &mut self.ui.picker else { return false };
        match key {
            Key::Named(NamedKey::Escape) => self.ui.picker = None,
            Key::Named(NamedKey::Backspace) => picker.backspace(),
            Key::Named(NamedKey::ArrowUp) => picker.step(-1),
            Key::Named(NamedKey::ArrowDown) => picker.step(1),
            Key::Character(c) if c.eq_ignore_ascii_case("j") => picker.step(1),
            Key::Character(c) if c.eq_ignore_ascii_case("k") => picker.step(-1),
            _ if repeat => {}
            Key::Character(c) if c.len() == 1 && c.as_bytes()[0].is_ascii_digit() => {
                if let Some(id) = picker.digit(c.as_bytes()[0] as char) {
                    self.choose_pane(id);
                }
            }
            _ => {
                let Some(id) = picker.selected() else { return true };
                match key {
                    Key::Named(NamedKey::Enter) => self.choose_pane(id),
                    Key::Character(c) if c.eq_ignore_ascii_case("r") => self.edit_pane(id),
                    Key::Character(c) if c.eq_ignore_ascii_case("f") => self.fork_selected(id),
                    Key::Character(c) if c.eq_ignore_ascii_case("h") => {
                        self.ui.picker = None;
                        if let Err(e) = self.offer_handoff(id, None, "") {
                            self.show_toast(&e.to_string(), 0xDB6D28);
                        }
                    }
                    _ => {}
                }
            }
        }
        true
    }
}
