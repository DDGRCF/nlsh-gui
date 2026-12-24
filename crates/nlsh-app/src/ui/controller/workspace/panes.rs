use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn spawn_in_current_pane(
        &mut self,
        dest: PaneId,
        agent: AgentKind,
        cwd: &Path,
        launch_cmd: &str,
        raw_input: &str,
    ) -> Result<()> {
        if let Some(rec) = self.registry.get(dest) {
            // An idle Agent still owns its PTY. Keep it behind the new tab.
            if rec.agent.is_agent() || rec.is_alt_screen || rec.command_running
                || rec.pid.is_some_and(nlsh_telemetry::proc_bind::foreground_command)
                || matches!(rec.activity, AgentActivity::Exited(_)) {
                if matches!(rec.activity, AgentActivity::Idle | AgentActivity::Online | AgentActivity::WaitingInput | AgentActivity::Exited(_)) {
                    self.spawn_pane_with(SpawnLayout::Stack, None, None, Some(dest), agent, cwd, launch_cmd)?;
                    self.show_toast("已在原位置打开，原会话保留在标签页", 0x58A6FF);
                    return Ok(());
                }
                self.ui.inline_banner = Some(InlineBanner::BusyPaneWarning {
                    pane: dest,
                    running_proc: rec.agent.as_str().to_string(),
                    cmd: launch_cmd.to_string(),
                    fallback_agent: agent,
                    fallback_cwd: cwd.to_path_buf(),
                });
                return Ok(());
            }
        }

        // Keep the idle shell intact until the replacement process has spawned.
        if agent.is_agent() {
            let previous = self.registry.get(dest).cloned()
                .ok_or_else(|| anyhow::anyhow!("原面板已关闭"))?;
            self.init_pane_runtime(dest, agent, cwd, launch_cmd)?;
            if let Some(rec) = self.registry.get_mut(dest) {
                rec.manual_title = previous.manual_title;
                rec.command_epoch = previous.command_epoch.wrapping_add(1);
            }
            self.ui.selection = None;
            self.ui.notices.remove(dest);
            self.last_cwd_override_ms.remove(&dest);
        } else if !launch_cmd.is_empty() {
            if let Some(rt) = self.panes.get(&dest) {
                rt.pty.write_line(launch_cmd);
            }
        }
        self.layout.apply_spawn(SpawnLayout::Current, None, None, Some(dest));
        self.activate_terminal();
        if !launch_cmd.is_empty() {
            let audit_path = self.cfg.audit_log_path.clone();
            let entry = AuditEntry {
                ts: now_unix_ms() / 1000,
                pane: dest.to_string(),
                input: raw_input.to_string(),
                command: launch_cmd.to_owned(),
                risk: "spawn_current".to_string(),
                confirmed: Some(true),
                exit_code: None,
            };
            if let Some(rt_h) = &self.rt {
                rt_h.spawn(async move {
                    let _ = write_audit(&audit_path, &entry).await;
                });
            }
        }
        self.show_toast(
            &format!("已在当前面板 {dest} 启动 {}", agent.display_name()),
            agent.brand_color_hex(),
        );
        Ok(())
    }

    pub(in crate::ui::controller) fn spawn_pane_with(
        &mut self,
        layout: SpawnLayout,
        dir: Option<Dir>,
        region: Option<nlsh_core::Region>,
        target: Option<PaneId>,
        agent: AgentKind,
        cwd: &Path,
        launch_cmd: &str,
    ) -> Result<PaneId> {
        let layout = if layout == SpawnLayout::Current {
            SpawnLayout::Split
        } else {
            layout
        };
        anyhow::ensure!(target.is_none_or(|id| self.layout.contains(id)), "目标面板已关闭");
        self.spawn_placed(agent, cwd, launch_cmd, |tree| tree.apply_spawn(layout, dir, region, target))
    }

    // Place before starting the PTY so the first frame and undo both see one creation.
    pub(in crate::ui::controller) fn spawn_placed(
        &mut self,
        agent: AgentKind,
        cwd: &Path,
        launch_cmd: &str,
        place: impl FnOnce(&mut LayoutTree) -> PaneId,
    ) -> Result<PaneId> {
        anyhow::ensure!(self.layout.pane_count() < 32, "工程面板已满");
        let before = self.layout.clone();
        let new_id = place(&mut self.layout);
        if let Err(e) = self.init_pane_runtime(new_id, agent, cwd, launch_cmd) {
            self.layout = before;
            return Err(e);
        }
        if agent.is_agent() || matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_)) {
            self.activate_terminal();
        }
        self.layout.commit_layout(&before, "新建面板");
        // The focused pane itself is the success feedback.
        self.hits.clear();
        Ok(new_id)
    }

    pub(in crate::ui::controller) fn init_pane_runtime(
        &mut self,
        id: PaneId,
        agent: AgentKind,
        cwd: &Path,
        launch_cmd: &str,
    ) -> Result<()> {
        if agent.is_agent() {
            // Launch recipes are shell-quoted argument lists, never shell programs.
            let args = shlex::split(launch_cmd).filter(|v| !v.is_empty())
                .ok_or_else(|| anyhow::anyhow!("无效的 Agent 启动参数"))?;
            self.init_with_agent(id, agent, cwd, "", &args, Vec::new())
        } else {
            self.init_with_agent(id, agent, cwd, launch_cmd, &[], Vec::new())
        }
    }

    pub(in crate::ui::controller) fn init_with_agent(&mut self, id: PaneId, agent: AgentKind, cwd: &Path,
                       launch_cmd: &str, argv: &[String], sources: Vec<nlsh_telemetry::history::Reference>) -> Result<()> {
        let mut args = argv.to_vec();
        let mut env = Vec::new();
        let native = crate::native::Monitor::prepare(agent, &mut args, &mut env, cwd,
            self.rt.as_ref().unwrap(), self.wake_cb.clone(), &sources)?;
        let pty = PanePty::spawn_with_agent(
            id,
            &self.cfg.shell,
            cwd,
            80,
            24,
            self.pty_tx.clone(),
            Some(Arc::clone(&self.wake_cb)), &args, sources, &env,
        )?;
        if let Some(runtime) = self.rt.as_ref() {
            pty.watch_exit(runtime, self.pty_tx.clone(), self.wake_cb.clone());
        }
        let mut rec = PaneRecord::new(id, cwd.to_string_lossy().into_owned());
        rec.pid = pty.child_pid;
        if let (Some(thread), Some(pid)) = (native.as_ref().and_then(|n| n.thread.as_ref()), rec.pid) { thread.bind(pid); }
        rec.agent = agent;
        if agent.is_agent() { rec.activity = AgentActivity::Online; }
        rec.ls_preview = self.registry.iter().find(|r| Path::new(&r.cwd) == cwd)
            .map(|r| r.ls_preview.clone()).unwrap_or_else(|| read_dir_preview(cwd));
        rec.l1_title = if agent.is_agent() {
            format!("{} 会话", agent.display_name())
        } else {
            "Shell 终端".into()
        };
        if !launch_cmd.is_empty() {
            pty.write_line(launch_cmd);
        }
        self.registry.insert(rec);
        self.launches.record(agent);
        self.ui.starting.insert(id, now_unix_ms());
        let previous = self.panes.insert(
            id,
            PaneRuntime {
                native,
                pty,
                vt: AlacrittyVtBackend::new(80, 24),
            },
        );
        if let Some(old) = previous {
            self.last_pane_sizes.retain(|(pid, _, _)| *pid != id);
            self.retire_runtime(old);
        }
        Ok(())
    }

    // Ownership moves off the event loop. PanePty::drop sends HUP, waits for
    // the child and releases the PTY. Large scrollback buffers also drop here.
    pub(in crate::ui::controller) fn retire_runtime(&mut self, pane: PaneRuntime) {
        pane.pty.stop_output();
        if let Some(runtime) = &self.rt {
            self.retiring.spawn_blocking_on(move || drop(pane), runtime.handle());
        }
    }

    pub(in crate::ui::controller) fn close_pane_runtime(&mut self, id: PaneId) {
        self.remove_run(id);
        self.ui.starting.remove(&id);
        self.grids.remove(&id);
        if let Some(pane) = self.panes.remove(&id) {
            self.retire_runtime(pane);
        }
        self.last_cwd_override_ms.remove(&id);
        self.last_pane_sizes.retain(|(pid, _, _)| *pid != id);
        self.ui.locked_panes.remove(&id);
        self.ui.notices.remove(id);
        self.registry.remove(id);
        if self.ui.picker.as_mut().is_some_and(|picker| picker.remove(id)) { self.ui.picker = None; }
        if self.ui.projects.editor.as_ref().is_some_and(|e| e.id == Some(id)) {
            self.ui.projects.editor = None;
        }
        if matches!(&self.ui.inline_banner,
            Some(InlineBanner::PendingConfirm { pane, .. }
                | InlineBanner::ManualClose { pane, .. }
                | InlineBanner::PendingCloseConfirm { pane, .. }
                | InlineBanner::BusyPaneWarning { pane, .. }) if *pane == id)
        {
            self.ui.inline_banner = None;
            self.dock_queue.clear();
        }
        if self.ui.selection.map(|s| s.pane == id).unwrap_or(false) {
            self.ui.selection = None;
        }
        if matches!(self.ui.focus_target, FocusTarget::PaneTerminal(p) if p == id) {
            self.activate_terminal();
        }
    }

    pub(in crate::ui::controller) fn activate_terminal(&mut self) {
        let id = self.layout.focused;
        if self.ui.focus_target != FocusTarget::PaneTerminal(id) {
            self.ui.ime_preedit = None;
            self.ui.selection = None;
            self.selecting_pane = None;
        }
        self.ui.focus_target = FocusTarget::PaneTerminal(id);
    }

    pub(in crate::ui::controller) fn sync_terminal_focus(&mut self) {
        if matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_)) {
            self.activate_terminal();
        }
    }

    pub(in crate::ui::controller) fn finish_resize(&mut self, cancel: bool) {
        self.ui.dragging_divider = false;
        if let Some(drag) = self.drag.take() {
            if cancel || self.layout.root == drag.before.root {
                self.layout = drag.before;
            } else {
                self.layout.commit_layout(&drag.before, "调整分隔线");
            }
        }
    }

    pub(in crate::ui::controller) fn navigate_layout(&mut self, redo: bool) {
        if self.ui.inline_banner.is_some() || self.drag.is_some() || self.reorder.is_some() {
            return;
        }
        let hidden = self.layout.hidden.len();
        let label = if redo { self.layout.redo_layout() } else { self.layout.undo_layout() };
        let verb = if redo { "重做" } else { "撤销" };
        let Some(label) = label else {
            self.show_toast(&format!("没有可{verb}的布局"), 0x8B949E);
            return;
        };
        self.cancel_dock_queue();
        self.hits.clear();
        self.pane_body_rects.clear();
        self.selecting_pane = None;
        self.ui.selection = None;
        self.ui.ime_preedit = None;
        self.activate_terminal();
        if self.layout.hidden.len() > hidden {
            self.show_toast(&format!("已{verb}{label} · 面板仍在后台，Alt+P 查看"), 0x58A6FF);
        } else {
            self.ui.toast = None;
        }
    }

    pub(in crate::ui::controller) fn manual_close_pending(&self) -> bool {
        matches!(self.ui.inline_banner, Some(InlineBanner::ManualClose { .. }))
    }

    pub(in crate::ui::controller) fn request_close_pane(&mut self, pid: PaneId) {
        if !self.layout.contains(pid) || self.ui.inline_banner.is_some() { return; }
        let Some(rec) = self.registry.get(pid) else { return };
        let ends_session = self.panes.len() == 1;
        let mut reason = if rec.is_busy_interactive() || rec.command_running
            || rec.pid.is_some_and(nlsh_telemetry::proc_bind::foreground_command)
        {
            format!("将终止 {} 的前台任务", rec.agent.display_name())
        } else {
            String::new()
        };
        if ends_session {
            if !reason.is_empty() { reason.push_str("，"); }
            reason.push_str("关闭最后一个面板将结束会话");
        }
        if !reason.is_empty() {
            self.cancel_dock_queue();
            self.ui.inline_banner = Some(InlineBanner::ManualClose { pane: pid, reason, ends_session });
            self.hits.clear();
            return;
        }
        self.finish_manual_close(pid, false);
    }

    pub(in crate::ui::controller) fn finish_manual_close(&mut self, pid: PaneId, ends_session: bool) {
        if !self.layout.contains(pid) || !self.panes.contains_key(&pid) { return; }
        if self.panes.len() == 1 {
            if ends_session {
                let _ = self.proxy.send_event(UserEvent::Quit);
            } else {
                // Another PTY exited while the user was reading the prompt.
                self.request_close_pane(pid);
            }
        } else if let Err(e) = self.retire_pane(pid) {
            self.show_toast(&format!("关闭失败 {e}"), 0xF85149);
        }
    }

    pub(in crate::ui::controller) fn send_cmd_to_pane(&mut self, pane: PaneId, cmd: &str, raw_input: &str, risk: &str) {
        if let Some(rt) = self.panes.get_mut(&pane) {
            rt.vt.scroll_to_bottom();
            rt.pty.write_line(cmd);
        }
        let audit_path = self.cfg.audit_log_path.clone();
        let entry = AuditEntry {
            ts: now_unix_ms() / 1000,
            pane: pane.to_string(),
            input: raw_input.to_string(),
            command: cmd.to_string(),
            risk: risk.to_string(),
            confirmed: Some(true),
            exit_code: None,
        };
        if let Some(rt_h) = &self.rt {
            rt_h.spawn(async move {
                let _ = write_audit(&audit_path, &entry).await;
            });
        }
    }
}
