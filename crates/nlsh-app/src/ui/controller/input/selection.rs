use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn hit_cell_at(&self, pane: PaneId, pos: (f32, f32)) -> Option<(usize, usize)> {
        let (_, r, cw, lh) = self.pane_body_rects.iter().find(|(id, _, _, _)| *id == pane)?;
        if *cw <= 0.0 || *lh <= 0.0 {
            return None;
        }
        let col = ((pos.0 - r[0]) / *cw).floor().max(0.0) as usize;
        let row = ((pos.1 - r[1]) / *lh).floor().max(0.0) as usize;
        Some((row, col))
    }

    pub(in crate::ui::controller) fn pane_at_pos(&self, pos: (f32, f32)) -> Option<PaneId> {
        self.pane_body_rects
            .iter().rev()
            .find(|(_, r, _, _)| {
                pos.0 >= r[0] - 10.0
                    && pos.0 <= r[0] + r[2] + 10.0
                    && pos.1 >= r[1] - 32.0
                    && pos.1 <= r[1] + r[3] + 10.0
            })
            .map(|(id, _, _, _)| *id)
    }

    pub(in crate::ui::controller) fn extract_selected_text(&self, sel: PaneSelection) -> String {
        let Some(rt) = self.panes.get(&sel.pane) else {
            return String::new();
        };
        let grid = rt.vt.snapshot();
        if grid.rows == 0 || grid.cols == 0 {
            return String::new();
        }
        let ((sr, sc), (er, ec)) = sel.normalized_range();
        let max_r = (grid.rows as usize).saturating_sub(1);
        let max_c = (grid.cols as usize).saturating_sub(1);
        let sr = sr.min(max_r);
        let er = er.min(max_r);
        let mut lines = Vec::new();
        for r in sr..=er {
            let c_start = if r == sr { sc.min(max_c) } else { 0 };
            let c_end = if r == er { ec.min(max_c) } else { max_c };
            let mut s = String::new();
            for c in c_start..=c_end {
                let idx = r * grid.cols as usize + c;
                if let Some(cell) = grid.cells.get(idx) {
                    if !cell.wide_spacer {
                        s.push(cell.ch);
                    }
                }
            }
            lines.push(s.trim_end().to_string());
        }
        lines.join("\n").trim_end_matches('\n').to_string()
    }

    fn selected_text(&self) -> Option<String> {
        let sel = self.ui.selection.filter(|s| !s.is_empty())?;
        let text = self.extract_selected_text(sel);
        (!text.is_empty()).then_some(text)
    }

    fn request_clip(&mut self, request: ClipRequest) {
        if self.clipboard.try_send(request).is_err() {
            self.show_toast("剪贴板忙，请稍后重试", 0xD29922);
        }
    }

    pub(in crate::ui::controller) fn copy_text(&mut self, text: String) {
        self.request_clip(ClipRequest::Copy(ClipSelection::Clipboard, text));
    }

    pub(in crate::ui::controller) fn copy_selection(&mut self) -> bool {
        let Some(txt) = self.selected_text() else { return false };
        self.copy_text(txt);
        true
    }

    pub(in crate::ui::controller) fn finish_selection(&mut self) {
        let Some(id) = self.selecting_pane.take() else { return };
        if self.ui.selection.is_some_and(|s| s.pane == id) {
            if let Some(text) = self.selected_text() {
                let _ = self.clipboard.try_send(ClipRequest::Copy(ClipSelection::Primary, text));
            }
        }
    }

    pub(in crate::ui::controller) fn paste_primary(&mut self) {
        if self.surface() != Surface::Workspace || self.ui.menu_help.is_some() || self.manual_close_pending()
            || self.drag.is_some() || self.reorder.is_some() || self.float_drag.is_some() || self.selecting_pane.is_some() {
            return;
        }
        let Some(hit) = self.hits.iter().rev().find(|h| crate::ui::cockpit::point_in_rect(self.ui.hover_pos, h.rect)) else { return };
        let HitTarget::PaneBody(id) = hit.target else { return };
        if !self.layout.contains(id) || !self.panes.contains_key(&id) { return; }
        self.choose_pane(id);
        self.request_clip(ClipRequest::Paste(ClipSelection::Primary, FocusTarget::PaneTerminal(id)));
    }

    pub(in crate::ui::controller) fn paste_from_clipboard(&mut self) {
        self.request_clip(ClipRequest::Paste(ClipSelection::Clipboard, self.ui.focus_target));
    }

    pub(in crate::ui::controller) fn apply_paste(&mut self, target: FocusTarget, text: Option<String>) {
        if self.input_target() != Some((Surface::Workspace, target)) { return; }
        let Some(txt) = text else {
            self.show_toast("无法读取剪贴板，请检查 wl-clipboard、xclip 或 xsel", 0xD29922);
            return;
        };
        if txt.is_empty() {
            return;
        }
        match self.ui.focus_target {
            FocusTarget::CommandDock => {
                let single_line = txt.replace(['\r', '\n'], " ");
                let idx = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                self.ui.dock_text.insert_str(idx, &single_line);
                self.ui.dock_cursor_byte = idx + single_line.len();
                self.refresh_live_route_hint();
            }
            FocusTarget::PaneTerminal(pid) => {
                if let Some(rt) = self.panes.get_mut(&pid) {
                    rt.vt.scroll_to_bottom();
                    let txt = txt.replace('\x1b', "").replace("\r\n", "\n").replace('\r', "\n");
                    if txt.contains('\n') {
                        let mut payload = b"\x1b[200~".to_vec();
                        payload.extend_from_slice(txt.as_bytes());
                        payload.extend_from_slice(b"\x1b[201~");
                        rt.pty.write_bytes(&payload);
                    } else {
                        rt.pty.write_bytes(txt.as_bytes());
                    }
                }
            }
        }
    }

    pub(in crate::ui::controller) fn update_hover_cursor(&mut self, pos: (f32, f32)) {
        let icon = if let Some((_,cursor))=crate::ui::chrome::edge(&self.ui,pos){cursor}
        else if crate::ui::chrome::button(&self.ui,pos).is_some(){CursorIcon::Pointer}
        else if self.reorder.is_some() {
            CursorIcon::Grabbing
        } else if let Some(d) = &self.drag {
            match d.axis {
                Axis::Vertical => CursorIcon::ColResize,
                Axis::Horizontal => CursorIcon::RowResize,
            }
        } else if self.selecting_pane.is_some() {
            CursorIcon::Text
        } else {
            let hit = self
                .hits
                .iter()
                .rev()
                .find(|h| {
                    pos.0 >= h.rect[0]
                        && pos.0 <= h.rect[0] + h.rect[2]
                        && pos.1 >= h.rect[1]
                        && pos.1 <= h.rect[1] + h.rect[3]
                })
                .map(|h| &h.target);
            match hit {
                Some(HitTarget::Divider { axis: Axis::Vertical, .. }) => CursorIcon::ColResize,
                Some(HitTarget::Divider { axis: Axis::Horizontal, .. }) => CursorIcon::RowResize,
                Some(HitTarget::FloatResize(_,0,_))=>CursorIcon::NsResize,
                Some(HitTarget::FloatResize(_,_,0))=>CursorIcon::EwResize,
                Some(HitTarget::FloatResize(_,x,y)) if x==y=>CursorIcon::NwseResize,
                Some(HitTarget::FloatResize(..))=>CursorIcon::NeswResize,
                Some(HitTarget::PaneHeader(id)) if self.layout.floating.active(*id)|| self.ui.motion.panes.len() > 1 => CursorIcon::Grab,
                Some(HitTarget::PaneBody(_)) | Some(HitTarget::DockArea) => CursorIcon::Text,
                Some(HitTarget::HelpOverlay)
                | Some(HitTarget::AgentMenuOverlay)
                | Some(HitTarget::SidebarArea) => CursorIcon::Default,
                Some(_) => CursorIcon::Pointer,
                None => CursorIcon::Default,
            }
        };
        if icon != self.last_cursor {
            self.last_cursor = icon;
            if let Some(w) = &self.window {
                w.set_cursor(icon);
            }
        }
    }
}
