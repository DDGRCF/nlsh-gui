//! Job terminals have their own scrollback and never enter the workspace layout.
use super::*;

impl State {
    pub(in crate::ui::controller) fn console_id(&self) -> Option<PaneId> {
        if !self.open || self.confirm.is_some() || !self.targets.is_empty() {
            return None;
        }
        self.job(self.cursor)
    }
    pub(in crate::ui::controller) fn input_id(&self) -> Option<PaneId> {
        if !self.input {
            return None;
        }
        self.console_id().filter(|id| self.jobs[id].code.is_none())
    }
}

impl CockpitApp {
    pub(super) fn reserve_run(&mut self, existing: Option<PaneId>) -> Result<PaneId> {
        if let Some(id) = existing {
            return Ok(id);
        }
        // A disjoint range of routing IDs keeps run output out of pane numbering.
        const LIMIT: u32 = 16;
        if self.run_terms.len() >= LIMIT as usize {
            let old = self
                .ui
                .runs
                .jobs
                .iter()
                .filter(|(_, j)| j.code.is_some())
                .min_by_key(|(_, j)| j.started)
                .map(|(&id, _)| id)
                .context("已有 16 个运行实例，请先停止一个")?;
            self.remove_run(old);
        }
        (0..LIMIT)
            .map(|n| PaneId(u32::MAX - n))
            .find(|id| !self.run_terms.contains_key(id))
            .context("没有空闲运行终端")
    }
    pub(super) fn console_size(&self) -> (u16, u16) {
        let [_, _, w, h] = view::geometry(&self.ui, true).console;
        (
            ((w - 20.) / self.atlas.mono_cell_w).floor().max(4.) as u16,
            ((h - 16.) / self.atlas.mono_line_h).floor().max(2.) as u16,
        )
    }
    pub(in crate::ui::controller) fn refresh_run_console(&mut self) {
        let Some(id) = self.ui.runs.console_id() else {
            return;
        };
        let (cols, rows) = self.console_size();
        let Some(rt) = self.run_terms.get_mut(&id) else {
            return;
        };
        if rt.vt.cols() != cols || rt.vt.rows() != rows {
            rt.vt.resize(cols, rows);
            if self.ui.runs.jobs[&id].code.is_none() {
                rt.pty.resize(cols, rows);
            }
        }
        let r = &mut self.ui.runs;
        if r.grid_id != Some(id) {
            r.grid = Default::default();
            r.grid_id = Some(id);
        }
        rt.vt.refresh_grid(&mut r.grid);
    }
    pub(in crate::ui::controller) fn write_run_input(&mut self, bytes: &[u8]) {
        if let Some(rt) = self
            .ui
            .runs
            .input_id()
            .and_then(|id| self.run_terms.get_mut(&id))
        {
            rt.vt.scroll_to_bottom();
            rt.pty.write_bytes(bytes);
        }
    }
    pub(in crate::ui::controller) fn scroll_run_console(&mut self, lines: i32) -> bool {
        if self.ui.runs.input
            || point_in_rect(self.ui.hover_pos, view::geometry(&self.ui, true).console)
        {
            if let Some(rt) = self
                .ui
                .runs
                .console_id()
                .and_then(|id| self.run_terms.get_mut(&id))
            {
                rt.vt.scroll_lines(lines);
                return true;
            }
        }
        false
    }
    pub(in crate::ui::controller) fn run_console_key(
        &mut self,
        event: &winit::event::KeyEvent,
    ) -> bool {
        if !self.ui.run_focused() || self.ui.menu_help.is_some() {
            return false;
        }
        let key = &event.logical_key;
        if self.mods.alt_key() && matches!(key,Key::Character(c) if c=="r") {
            if !event.repeat {
                self.ui.runs.dismiss();
            }
            return true;
        }
        if let Some(id) = self.ui.runs.console_id() {
            let rt = self.run_terms.get_mut(&id).unwrap();
            let lines = i32::from(rt.vt.rows()).max(2) - 1;
            match key {
                Key::Named(NamedKey::PageUp) => rt.vt.scroll_lines(lines),
                Key::Named(NamedKey::PageDown) => rt.vt.scroll_lines(-lines),
                Key::Named(NamedKey::End) if !self.ui.runs.input => rt.vt.scroll_to_bottom(),
                _ if self.ui.runs.input => {
                    if matches!(key, Key::Named(NamedKey::Escape)) {
                        self.ui.runs.input = false;
                    } else if let Some(bytes) = encode_winit_key(event, self.mods) {
                        self.write_run_input(&bytes);
                    }
                }
                _ => return false,
            }
            return true;
        }
        false
    }
}
