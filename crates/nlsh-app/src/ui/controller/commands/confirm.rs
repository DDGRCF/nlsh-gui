use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn confirm_inline_banner(&mut self, secondary: bool) {
        let Some(banner) = self.ui.inline_banner.take() else { return };
        match banner {
            InlineBanner::ManualClose { pane, ends_session, .. } => {
                self.finish_manual_close(pane, ends_session);
                return;
            }
            InlineBanner::PendingConfirm { pane, cmd, .. } => {
                self.send_cmd_to_pane(pane, &cmd, &cmd, "grey");
            }
            InlineBanner::PendingCloseConfirm {
                pane,
                remaining_steps,
                raw_input,
                ..
            } => {
                let result = self.layout.apply_ui(pane, UiOp::Close, None, None, None, None);
                if let Ok(out) = result {
                    if let Some(c) = out.closed {
                        self.close_pane_runtime(c);
                    }
                    if !remaining_steps.is_empty() {
                        self.execute_intent_queue(remaining_steps, &raw_input, self.layout.focused);
                    } else {
                        self.dock_status("applied");
                        self.show_toast(&out.summary, 0x3FB950);
                    }
                } else if let Err(e) = result {
                    self.dock_queue.clear();
                    self.dock_status("failed");
                    self.show_toast(&format!("关闭失败: {e}"), 0xF85149);
                }
            }
            InlineBanner::BusyPaneWarning {
                pane,
                cmd,
                fallback_agent,
                fallback_cwd,
                ..
            } => {
                if secondary {
                    if !cmd.is_empty() {
                        self.send_cmd_to_pane(pane, &cmd, &cmd, "forced_busy");
                    }
                } else {
                    if let Err(e) = self.spawn_pane_with(
                        SpawnLayout::Split,
                        Some(Dir::Right),
                        None,
                        Some(pane),
                        fallback_agent,
                        &fallback_cwd,
                        &cmd,
                    ) {
                        self.dock_queue.clear();
                        self.show_toast(&format!("开面板失败: {e}"), 0xF85149);
                    }
                }
            }
            InlineBanner::PendingFix { .. }
            | InlineBanner::Blocked { .. } => {}
        }
        self.advance_dock_queue();
        if self.ui.dock_text.is_empty() { self.return_from_dock(); }
    }
}
