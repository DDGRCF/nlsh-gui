use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn execute_intent_queue(
        &mut self,
        steps: Vec<ModelIntent>,
        raw_input: &str,
        _fallback_pane: PaneId,
    ) {
        self.feedback.plan(&steps);
        let plan = match crate::ui::panel_plan::Plan::check(&self.layout, steps, raw_input) {
            Ok(plan) => plan,
            Err(reason) => {
                self.dock_status("rejected");
                self.dock_queue.clear();
                self.show_toast(&reason, 0xDB6D28);
                return;
            }
        };
        let mut completed=0;
        if let Err(e) = self.apply_counted(plan, raw_input,&mut completed) {
            self.dock_status(if completed>0 {"partial"}else{"failed"});
            self.dock_queue.clear();
            self.show_toast(&e.to_string(), 0xF85149);
        }else if self.ui.inline_banner.is_none(){
            self.dock_status("applied");
        }
    }

    pub(in crate::ui::controller) fn apply_plan(&mut self, plan: crate::ui::panel_plan::Plan, raw_input: &str) -> Result<()> {
        self.apply_counted(plan,raw_input,&mut 0)
    }

    pub(in crate::ui::controller) fn apply_counted(&mut self,plan:crate::ui::panel_plan::Plan,raw_input:&str,completed:&mut usize)->Result<()>{
        let before = self.layout.clone();
        let result = self.run_plan(plan, raw_input,completed);
        // Partial execution can leave successful steps even if a later spawn failed.
        self.layout.commit_layout(&before, "布局指令");
        result
    }

    pub(in crate::ui::controller) fn run_plan(&mut self, mut plan: crate::ui::panel_plan::Plan, raw_input:&str,completed:&mut usize) -> Result<()> {
        let total = plan.pending.len();
        let mut last_ui_summary: Option<String> = None;
        while let Some(step_intent) = plan.next() {
            match step_intent {
                ModelIntent::Spawn { layout, dir, region, target, agent, .. } => {
                    let anchor = target.as_deref().map(|s| self.resolve_pane_ref(s));
                    let dest = anchor.unwrap_or(self.layout.focused);
                    let cwd = self.registry.get(dest).map(|r| PathBuf::from(&r.cwd)).unwrap_or_else(|| self.cwd.clone());
                    let cmd = self.with_pi_binding(build_agent_launch_cmd(agent, None, None, ""));
                    let result = if layout == SpawnLayout::Current {
                        self.spawn_in_current_pane(dest, agent, &cwd, &cmd, raw_input)
                    } else {
                        self.spawn_pane_with(layout, dir, region, anchor, agent, &cwd, &cmd).map(|_| ())
                    };
                    if let Err(e) = result {
                        plan.fail();
                        anyhow::bail!("启动失败 {e}");
                    }
                }
                ModelIntent::Ui {
                    pane,
                    op,
                    target,
                    region,
                    dir,
                    step,
                } => {
                    let pid = self.resolve_pane_ref(&pane);
                    let tgt = target.as_deref().map(|t| self.resolve_pane_ref(t));
                    if op == UiOp::Close {
                        // 模型可能选中错误的面板，关闭前始终显示目标供用户核对。
                        let running = self.registry.get(pid)
                            .map(|rec| rec.agent.as_str().to_string())
                            .unwrap_or_else(|| "shell".into());
                        self.ui.inline_banner = Some(InlineBanner::PendingCloseConfirm {
                            pane: pid,
                            running,
                            remaining_steps: plan.pending.into_iter().collect(),
                            raw_input: raw_input.to_string(),
                        });
                        return Ok(());
                    }
                    let before_split = (op == UiOp::Split).then(|| self.layout.clone());
                    match self.layout.apply_ui(pid, op, tgt, region, dir, step) {
                        Ok(out) => {
                            if let Some(new_id) = out.spawned {
                                let base_cwd = self
                                    .registry
                                    .get(pid)
                                    .map(|r| PathBuf::from(&r.cwd))
                                    .unwrap_or_else(|| self.cwd.clone());
                                if let Err(e) = self.init_pane_runtime(new_id, AgentKind::Shell, &base_cwd, "") {
                                    if let Some(before) = before_split {
                                        self.layout = before;
                                    }
                                    plan.fail();
                                    anyhow::bail!("分屏失败: {e}");
                                }
                            }
                            if let Some(closed_id) = out.closed {
                                self.close_pane_runtime(closed_id);
                            }
                            self.apply_view_op(op);
                            self.sync_terminal_focus();
                            last_ui_summary = Some(out.summary);
                        }
                        Err(e) => {
                            plan.fail();
                            anyhow::bail!("布局操作失败: {e}");
                        }
                    }
                }
                _ => {
                    plan.fail();
                    anyhow::bail!("非法操作");
                }
            }
            *completed+=1;
        }
        if let Some(sum) = last_ui_summary.filter(|s| !s.is_empty() && total == 1) {
            self.show_toast(&sum, 0x3FB950);
        }
        Ok(())
    }

    pub(in crate::ui::controller) fn apply_view_op(&mut self, op: UiOp) {
        if matches!(op, UiOp::Notices | UiOp::Files | UiOp::Git | UiOp::Picker) {
            self.ui.notices.open = false;
            self.ui.picker = None;
            self.ui.git_picker = None;
            self.ui.explorer.close();
            self.ui.help_overlay_open = false;
            self.ui.agent_menu_open = false;
        }
        match op {
            UiOp::SidebarOn => self.ui.set_sidebar_open(true),
            UiOp::SidebarOff => {
                self.ui.explorer.close();
                self.ui.set_sidebar_open(false);
            }
            UiOp::Files => {
                self.ui.explorer.open(&self.ui.shell_sidebar, self.ui.sidebar_scroll);
                self.refresh_sidebar_if_needed(true);
            }
            UiOp::Notices => {
                self.sync_notice_board();
                self.ui.notices.toggle();
            }
            UiOp::Git => self.open_git(),
            UiOp::Picker => self.ui.picker = Some(crate::ui::picker::Picker::new(&self.layout, self.layout.focused)),
            UiOp::ReadAll => self.ui.notices.read_all(),
            UiOp::Mute | UiOp::Unmute => {
                self.ui.notices.muted = op == UiOp::Mute;
                self.show_toast(if self.ui.notices.muted { "已开启免打扰" } else { "已恢复通知" }, 0x58A6FF);
            }
            _ => (),
        }
    }
}
