use super::*;

// Budget by cells so a wide terminal cannot consume a narrow terminal's entire allowance.
fn history_rows(cells_per_pane: usize, cols:u16, visible:bool)->usize {
    (cells_per_pane/usize::from(cols)).clamp(128,if visible{4000}else{512})
}

impl CockpitApp {
    pub(super) fn drain_pty_and_events(&mut self) -> bool {
        let mut dirty = false;
        let now = now_unix_ms();

        let mut notifications = Vec::new();
        let mut per_pane_bytes: HashMap<PaneId, usize> = HashMap::new();
        let cells_per_pane=320_000/self.panes.len().max(1);
        let mut check_exits = self.last_probe.elapsed() >= Duration::from_millis(500);
        while let Ok(msg) = self.pty_rx.try_recv() {
            if let Some(rt)=self.run_terms.get_mut(&msg.pane_id) {
                if rt.pty.child_pid!=msg.child_pid {continue;}
                if msg.eof {
                    if let Some(job)=self.ui.runs.jobs.get_mut(&msg.pane_id){job.eof=true;}
                    check_exits=true;
                } else {
                    rt.vt.feed(&msg.bytes);
                    dirty |= self.ui.runs.console_id()==Some(msg.pane_id);
                    let count=per_pane_bytes.entry(msg.pane_id).or_default();
                    *count+=msg.bytes.len();
                    if *count>=64*1024 {(self.wake_cb)();break;}
                }
                continue;
            }
            if self.panes.get(&msg.pane_id).is_none_or(|rt| rt.pty.child_pid != msg.child_pid) {
                continue;
            }
            if msg.eof {
                check_exits |= self.panes.contains_key(&msg.pane_id);
                continue;
            }
            if let Some(rt) = self.panes.get_mut(&msg.pane_id) {
                // Hidden PTYs still process every byte. Do not redraw unrelated panes
                // on every chunk of a background build.
                dirty |= self.grids.contains_key(&msg.pane_id) || !msg.osc_events.is_empty();
                let count = per_pane_bytes.entry(msg.pane_id).or_insert(0);
                *count += msg.bytes.len();
                // Apply the budget before a burst can fill the default history.
                if *count == msg.bytes.len() {
                    let visible=self.remote.is_none() && self.window.is_some() &&
                        (self.grids.contains_key(&msg.pane_id)||msg.pane_id==self.layout.focused);
                    rt.vt.limit_history(history_rows(cells_per_pane,rt.vt.cols(),visible));
                }
                rt.vt.feed(&msg.bytes);
                let mut focused_cmd_finished = false;
                if let Some(rec) = self.registry.get_mut(msg.pane_id) {
                    rec.last_output_ms = now;
                    rec.last_active_ms = now;
                    rec.is_alt_screen = rt.vt.is_alt_screen();
                    for ev in msg.osc_events {
                        if (rt.native.is_some() || rt.pty.manual().is_some()) && !matches!(ev, OscEvent::Title(_) | OscEvent::CwdChanged(_)) {
                            continue;
                        }
                        match ev {
                            OscEvent::CwdChanged(new_cwd) => {
                                if rec.cwd != new_cwd {
                                    rec.cwd = new_cwd.clone();
                                    rec.ls_preview = read_dir_preview(Path::new(&new_cwd));
                                    self.last_cwd_override_ms.insert(msg.pane_id, now);
                                }
                            }
                            OscEvent::CmdStart => {
                                rec.command_epoch += 1;
                                rec.command_running = true;
                                rec.last_exit_code = None;
                                rec.session_title = None;
                                rec.activity = AgentActivity::Running;
                            }
                            // Bash also runs PROMPT_COMMAND after empty input.
                            OscEvent::CmdFinished(_) if !rec.command_running => {}
                            OscEvent::CmdFinished(code) => {
                                if rec.agent.is_agent() {
                                    if let Some(c) = code.filter(|c| *c != 0) {
                                        notifications.push((msg.pane_id, rec.agent, notices::Kind::Exit(c)));
                                    }
                                    self.ui.notices.reset(msg.pane_id);
                                }
                                rec.command_epoch += 1;
                                rec.command_running = false;
                                rec.activity = if code.is_some_and(|c| c != 0) {
                                    AgentActivity::Error
                                } else {
                                    AgentActivity::Idle
                                };
                                rec.last_exit_code = code;
                                rec.session_title = code.filter(|c| *c != 0).map(|c| format!("退出码 {c}"));
                                if msg.pane_id == self.layout.focused {
                                    focused_cmd_finished = true;
                                }
                            }
                            OscEvent::Title(t) => {
                                rec.set_terminal_title(&t);
                            }
                            OscEvent::PromptStart => {
                                if rec.command_running {
                                    rec.command_epoch += 1;
                                    rec.command_running = false;
                                    rec.activity = AgentActivity::Idle;
                                }
                            }
                        }
                    }
                }
                if focused_cmd_finished {
                    self.last_sidebar_refresh = Instant::now() - Duration::from_secs(10);
                }
                if *count >= 64 * 1024 {
                    (self.wake_cb)();
                    break;
                }
            }
        }

        // Check before applying asynchronous plans, so an exited target cannot be reused.
        if check_exits {
            let finished:Vec<_>=self.run_terms.iter().filter_map(|(&id,rt)| {
                let j=self.ui.runs.jobs.get(&id)?;
                if !j.eof || j.code.is_some(){return None;}
                rt.pty.exit_code().map(|code|(id,code))
            }).collect();
            for (id,code) in finished {dirty|=self.finish_run(id,code);}
            let exited: Vec<_> = self.panes.iter().filter_map(|(&id, rt)| {
                rt.pty.exit_code().map(|code| (id, code))
            }).collect();
            for (id, code) in exited {
                dirty = true;
                if self.panes.len() == 1 {
                    if let Some(rec) = self.registry.get_mut(id) {
                        rec.activity = AgentActivity::Exited(code);
                        rec.command_running = false;
                    }
                    self.dock_queue.clear();
                    self.discard_inference = true;
                    return true;
                }
                if let Err(err) = self.retire_pane(id) {
                    tracing::warn!("回收面板 {id} 失败 {err}");
                    continue;
                }
                notifications.retain(|(pane, _, _)| *pane != id);
                if code != 0 {
                    self.show_toast(&format!("{id} 已退出，退出码 {code}"), 0xDB6D28);
                }
            }
        }

        while let Ok(res) = self.async_rx.try_recv() {
            dirty = true;
            match res {
                AsyncResult::ModelLoaded(generation,ok) => {
                    if generation!=self.model_generation{continue;}
                    self.ui.model_loading = false;
                    if !ok {
                        self.model_failed = true;
                        self.ui.model_available=false;
                        self.activate_terminal();
                        self.show_toast("模型加载失败，AI 不可用，请检查模型文件", 0xDB6D28);
                    }
                }
                AsyncResult::FilePreview(id,result) => {
                    if let Some(d)=self.ui.explorer.dialog.as_mut().filter(|d|d.id==id) {
                        match result {Ok(items)=>d.items=items,Err(err)=>d.message=format!("{err:#}")}
                    }
                }
                AsyncResult::FileDone(id,result) => {
                    if self.ui.explorer.dialog.as_ref().is_some_and(|d|d.id==id){
                        match result {
                            Ok(count)=>{
                                self.ui.explorer.dialog=None;
                                self.ui.explorer.marked.clear();
                                self.show_toast(&format!("已完成 {count} 项"),0x34D399);
                            }
                            Err(err)=>{
                                let d=self.ui.explorer.dialog.as_mut().unwrap();
                                d.busy=false;
                                d.message=format!("{err:#}");

                            }
                        }
                    }
                    self.last_sidebar_refresh=Instant::now()-Duration::from_secs(3);
                    self.refresh_sidebar_if_needed(true);
                }
                AsyncResult::Copied(true) => self.show_toast("已复制到剪贴板", 0x58A6FF),
                AsyncResult::Copied(false) => self.show_toast("复制失败，请检查 wl-clipboard、xclip 或 xsel", 0xD29922),
                AsyncResult::Paste(target, text) => self.apply_paste(target, text),
                AsyncResult::OpenError(error) => self.show_toast(&error, 0xDB6D28),
                AsyncResult::Sessions(id,names)=>{
                    if let Some(p)=self.ui.palette.as_mut().filter(|p|p.id==id){p.sessions(names);}
                }
                AsyncResult::Hosts(id,names)=>{
                    if let Some(p)=self.ui.palette.as_mut().filter(|p|p.id==id){p.hosts(names);}
                }
                AsyncResult::Index(id,paths)=>{
                    if let Some(p)=self.ui.palette.as_mut().filter(|p|p.id==id) {p.files(paths);}
                }
                AsyncResult::Sidebar(data, catalog) => {
                    if data.cwd == self.sidebar_cwd() {
                        self.ui.runs.sync(data.cwd.clone(), catalog, &self.ui.projects.current);
                    }
                    self.apply_sidebar(data);
                }
                AsyncResult::Diff(target, lines) => {
                    self.diff_pending = false;
                    if let Some(p) = &mut self.ui.git_picker {
                        if p.preview.as_ref() == Some(&target) {
                            p.lines = lines;
                        }
                    }
                }
                AsyncResult::Topic(search) => self.finish_reference(search),
                AsyncResult::Stage(result) => {
                    if let Some(p) = &mut self.ui.git_picker { p.error = result.err(); }
                    self.stage_pending = false;
                    self.stage_refresh = true;
                    self.last_sidebar_refresh = Instant::now() - Duration::from_secs(4);
                }
                AsyncResult::BrainInfer {
                    raw_input,
                    submitted,
                    res,
                } => {
                    self.ui.inferring = false;
                    if let Ok(intent) = &res { self.feedback.prediction(intent); }
                    if std::mem::take(&mut self.discard_inference) {
                        self.dock_status("cancelled");
                        self.feedback_finish();
                        self.advance_dock_queue();
                        continue;
                    }
                    match res {
                        Ok(ModelIntent::Ignore) => {
                            self.dock_status("ignored");
                            self.dock_queue.clear();
                            self.show_toast("没有识别到明确的面板操作", 0x9BA4B5);
                        }
                        Ok(intent) => {
                            let target_pane_at_submit = submitted.focused;
                            if self.layout.hidden != submitted.hidden || self.layout.root != submitted.root
                                || self.layout.floating != submitted.floating
                                || self.layout.zoomed != submitted.zoomed
                                || self.layout.focused != target_pane_at_submit
                                || !self.panes.contains_key(&target_pane_at_submit)
                                || self.surface() != Surface::Workspace
                                || self.drag.is_some() || self.reorder.is_some()
                                || self.ui.inline_banner.is_some()
                            {
                                self.dock_queue.clear();
                                self.dock_status("stale");
                                self.show_toast("界面已改变，已取消本次及排队操作", 0xDB6D28);
                                self.feedback_finish();
                                continue;
                            }
                            if let ModelIntent::Handoff { pane, agent } = &intent {
                                self.dock_queue.clear();
                                if let Err(err)=self.model_handoff(&raw_input,pane,agent) {
                                    self.dock_status("rejected");
                                    self.show_toast(&err.to_string(),0xDB6D28);
                                }
                                self.feedback_finish();
                                continue;
                            }
                            if matches!(intent, ModelIntent::Clarify { .. }) {
                                self.dock_queue.clear();
                                self.dock_status("clarify");
                                self.clarify_pane(&raw_input);
                                self.show_toast("请选择目标面板，操作尚未执行", 0xDB6D28);
                                self.feedback_finish();
                                continue;
                            }
                            let steps = match crate::ui::panel_plan::semantic::model_steps(
                                intent, &raw_input, &self.layout, &self.scoped_registry()
                            ) {
                                Ok(steps) => steps,
                                Err(reason) => {
                                    self.dock_status("rejected");
                                    self.dock_queue.clear();
                                    if reason.contains("多个") {
                                        self.clarify_pane(&raw_input);
                                    }
                                    self.show_toast(&reason, 0xDB6D28);
                                    self.feedback_finish();
                                    continue;
                                }
                            };
                            self.execute_intent_queue(
                                steps,
                                &raw_input,
                                target_pane_at_submit,
                            );
                        }
                        Err(e) => {
                            self.dock_status("failed");
                            self.dock_queue.clear();
                            self.show_toast(&format!("推理失败: {e}"), 0xF85149);
                        }
                    }
                    self.feedback_finish();
                    self.advance_dock_queue();
                }
            }
        }

        // Each PTY owns its event channel. Retiring a pane drops its receiver.
        for (&id, rt) in &mut self.panes {
            if rt.native.is_none() && !check_exits && !per_pane_bytes.contains_key(&id){continue;}
            let Some(rec) = self.registry.get_mut(id) else { continue };
            if matches!(rec.activity, AgentActivity::Exited(_)) { continue; }
            if rt.native.is_none(){
                let previous=rt.pty.manual();
                for (agent,state) in rt.pty.poll_manual(){
                    dirty |= rec.agent!=agent || rec.activity!=state;
                    if rec.agent!=agent{
                        rec.model_name.clear();
                        rec.thinking.clear();
                        rec.context=Default::default();
                        rec.session_title=None;
                        self.ui.notices.reset(id);
                    }
                    rec.agent=agent;
                    rec.activity=state;
                    if let Some(kind)=self.ui.notices.observe(id,agent,state,now){
                        notifications.push((id,agent,kind));
                    }
                }
                if previous.is_some() && rt.pty.manual().is_none(){
                    rec.command_epoch+=1;
                    rec.agent=AgentKind::Shell;
                    rec.activity=AgentActivity::Online;
                    rec.command_running=false;
                    rec.model_name.clear();
                    rec.thinking.clear();
                    rec.context=Default::default();
                    rec.session_title=None;
                    self.ui.notices.reset(id);
                    dirty=true;
                }
            }
            for _ in 0..128 {
                let Some(state)=rt.native.as_mut().and_then(|n|n.next()) else{break};
                dirty |= rec.activity != state;
                rec.activity = state;
                if let Some(kind) = self.ui.notices.observe(id, rec.agent, state, now) {
                    notifications.push((id, rec.agent, kind));
                }
            }
        }

        // 每 500ms 提交一次快照，进程和会话探测在后台执行。
        if self.last_probe.elapsed() >= Duration::from_millis(500) {
            self.last_probe = Instant::now();
            self.checkpoint_view();
            while let Some(result) = self.retiring.try_join_next() {
                if let Err(e) = result {
                    tracing::warn!("后台回收面板失败 {e}");
                }
            }
            let mut latest = self.telemetry.latest();
            if latest.updated_ms != self.telemetry_snap.updated_ms {
                dirty = true;
                let tel_ms = latest.updated_ms.max(0) as u64;
                for (pid, pt) in &latest.panes {
                    if let Some(rec) = self.registry.get_mut(*pid) {
                        // 不允许上条命令的慢快照覆盖新的开始或结束事件。
                        if rec.pid != pt.pid || rec.command_epoch != pt.command_epoch || matches!(rec.activity, AgentActivity::Exited(_)) {
                            continue;
                        }
                        let managed = self.panes.get(pid).is_some_and(|rt| rt.native.is_some() || rt.pty.manual().is_some());
                        if managed && pt.agent != rec.agent { continue; }
                        if rec.agent != pt.agent {
                            rec.context = Default::default();
                            rec.model_name.clear();
                            rec.thinking.clear();
                        }
                        if !managed { rec.activity = pt.activity; }
                        if let Some(kind) = self.ui.notices.observe(*pid, pt.agent, rec.activity, now) {
                            notifications.push((*pid, pt.agent, kind));
                        }
                        if !rec.last_exit_code.is_some_and(|c| c != 0) {
                            rec.session_title = pt.title.clone();
                        }
                        rec.agent = pt.agent;
                        if !pt.model_name.is_empty() {
                            rec.model_name = pt.model_name.clone();
                        }
                        if !pt.thinking.is_empty() {
                            rec.thinking = pt.thinking.clone();
                        }
                        if pt.context.used_tokens > 0 {
                            rec.context = pt.context.clone();
                        }
                        if let Some(live_cwd) = &pt.live_cwd {
                            let suppress_until = self
                                .last_cwd_override_ms
                                .get(pid)
                                .copied()
                                .unwrap_or(0)
                                .saturating_add(1500);
                            if !live_cwd.is_empty()
                                && rec.cwd != *live_cwd
                                && tel_ms > suppress_until
                            {
                                rec.cwd = live_cwd.clone();
                                rec.ls_preview = read_dir_preview(Path::new(live_cwd));
                            }
                        }
                    }
                }
                for (&agent, q) in &latest.quotas {
                    if let Some(rec) = self.registry.iter().filter(|r| r.agent == agent && agent.is_agent())
                        .min_by_key(|r| (r.id != self.layout.focused, r.id.0)) {
                        if self.ui.notices.quota(agent, q, now) {
                            notifications.push((rec.id, agent, notices::Kind::Quota));
                        }
                    }
                }
                // Preserve metadata between slower background probes, never across PTY replacements.
                for (id,old) in self.telemetry_snap.panes.drain(){
                    if self.registry.get(id).is_some_and(|rec|rec.pid==old.pid && rec.command_epoch==old.command_epoch){
                        latest.panes.entry(id).or_insert(old);
                    }
                }
                self.telemetry_snap = latest;
            }

            let mut probe_inputs = Vec::new();
            let all=self.last_background_probe.elapsed()>=Duration::from_secs(2);
            if all{self.last_background_probe=Instant::now();}
            let budget=320_000/self.panes.len().max(1);
            for (pid,rt) in &mut self.panes {
                let visible=self.grids.contains_key(pid) && self.remote.is_none() && self.window.is_some();
                rt.vt.limit_history(history_rows(budget,rt.vt.cols(),visible));
                if !visible && !all && self.telemetry_snap.panes.get(pid).is_some_and(|t|
                    self.registry.get(*pid).is_some_and(|r|r.pid==t.pid && r.command_epoch==t.command_epoch)){
                    continue;
                }
                if let Some(rec) = self.registry.get_mut(*pid) {
                    if matches!(rec.activity, AgentActivity::Exited(_)) {
                        continue;
                    }
                    probe_inputs.push(PaneProbeInput {
                        id: *pid,
                        pid: rec.pid,
                        cwd: rec.cwd.clone(),
                        command_running: rec.command_running,
                        command_epoch: rec.command_epoch,
                        last_exit_code: rec.last_exit_code,
                    });
                }
            }
            self.telemetry.update_panes(probe_inputs);
        }

        for (id, agent, kind) in notifications {
            let viewing = self.ui.window_focused && self.layout.focused == id;
            if self.ui.notices.push(id, agent, kind, now, viewing) && (self.session_name.is_some() || self.window.is_some()) {
                if let Some(item) = self.ui.notices.items.front() {
                    notices::desktop(item.clone(), self.proxy.clone());
                }
            }
            dirty = true;
        }
        dirty |= self.ui.notices.expire(now);
        if self.quit_armed.is_some_and(|t| t.elapsed() >= Duration::from_secs(3)) {
            self.quit_armed = None;
            dirty = true;
        }

        let expired = match &self.ui.inline_banner {
            Some(InlineBanner::Blocked { until_ms, .. }) => now >= *until_ms,
            _ => false,
        };
        if self.ui.toast.as_ref().is_some_and(|(_, _, until)| now >= *until) {
            self.ui.toast = None;
            dirty = true;
        }
        if expired {
            self.ui.inline_banner = None;
            dirty = true;
        }

        dirty
    }
}
