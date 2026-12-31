use super::*;

impl ApplicationHandler<UserEvent> for CockpitApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.started {
            self.started = true;
            self.attach(event_loop).expect("创建 Wayland/X11 窗口失败");
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.resume_remote_after_menu();
        let mut remote_dirty=false;
        for r in self.parked.iter_mut().chain(self.remote.iter_mut()) {
            let first=!r.has_session();
            let changed=r.tick();
            if first && r.has_session(){
                self.ssh_history.remember(&r.host);
                self.projects.remote.entry(r.destination()).or_default();
            }
            remote_dirty|=changed && !r.parked;
        }
        if remote_dirty && self.remote.is_some(){
            if let Some(w)=&self.window{w.request_redraw();}
        }
        if self.window.is_some() && self.remote.is_none() { self.refresh_sidebar_if_needed(false); }
        // 静止窗口也需要触发遥测与过期提示。
        if self.last_probe.elapsed() >= Duration::from_millis(500) && self.drain_pty_and_events() && self.remote.is_none() {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        if self.panes.len() == 1 && self.registry.get(self.layout.focused)
            .is_some_and(|rec| matches!(rec.activity, AgentActivity::Exited(_))) {
            event_loop.exit();
            return;
        }
        self.sync_ime();
        let probe = self.last_probe + Duration::from_millis(500);
        let mut next = self.tick_hints().map_or(probe, |due| due.min(probe));
        if let (Some(w),Some(hint))=(&self.window,&self.ui.dock_result){
            let now=Instant::now();
            if hint.until<=now {self.ui.dock_result=None;w.request_redraw();}
            else if self.ui.motion.enabled && hint.until-now<=Duration::from_millis(200){
                let due=self.last_anim_tick+Duration::from_millis(25);
                if due<=now{w.request_redraw();}else{next=next.min(due);}
            }else{
                next=next.min(if self.ui.motion.enabled{hint.until-Duration::from_millis(200)}else{hint.until});
            }
        }
        if self.window.is_some() && (!self.ui.starting.is_empty() || (self.ui.inferring && self.ui.motion.enabled)) {
            // Drive the small loading pulse at low frequency even with layout motion disabled.
            let due = self.last_anim_tick + Duration::from_millis(50);
            if due <= Instant::now() {
                if let Some(w) = &self.window { w.request_redraw(); }
            } else {
                next = next.min(due);
            }
        }
        let hovered = if self.ui.window_focused && self.surface() == Surface::Workspace
            && self.drag.is_none() && self.reorder.is_none() {
            self.hits.iter().filter(|h| crate::ui::cockpit::point_in_rect(self.ui.hover_pos,h.rect))
                .find_map(|h|crate::ui::cockpit::layout_history::Tip::of(&h.target))
        } else { None };
        let (changed, due) = self.ui.history_hover.tick(hovered, Instant::now());
        if let Some(at) = due { next = next.min(at); }
        if changed {
            if let Some(w) = &self.window { w.request_redraw(); }
        }
        event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(next));
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Quit => event_loop.exit(),
            UserEvent::Agent(raw, sent, reply) => {
                self.drain_pty_and_events();
                let result = self.agent_response(&raw, sent);
                let _ = reply.send(result.to_string());
                if let Some(w) = &self.window { w.request_redraw(); }
            }
            UserEvent::Session(action, reply) => {
                let result = match self.session_request(event_loop, action) {
                    Ok(text) => format!("OK {text}"),
                    Err(e) => format!("ERR {e}"),
                };
                let _ = reply.send(result);
            }
            UserEvent::Notice(id) => {
                if self.panes.contains_key(&id) {
                    if let Err(e) = self.attach(event_loop) {
                        tracing::warn!("恢复通知窗口失败 {e}");
                        return;
                    }
                    if self.remote.is_none(){self.jump_notice(id);}
                }
            }
            UserEvent::Wake => {
                self.wake_pending.store(false,std::sync::atomic::Ordering::Release);
                if self.drain_pty_and_events() && self.remote.is_none() {
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.window.as_ref().is_none_or(|w| w.id() != window_id) { return; }
        // Early returns in key handlers must not defer focus changes to a redraw.
        let input = matches!(event, WindowEvent::MouseInput { .. } | WindowEvent::KeyboardInput { .. });
        if let (Some(xim), WindowEvent::Ime(ime)) = (&mut self.xim, &event) {
            if !xim.accept(ime, self.ime_target.is_some()) { return; }
        }
        let composing = self.ui.ime_preedit.is_some();
        self.dispatch_window_event(event_loop, event);
        if input { self.sync_input_target(composing); }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.finish_resize(false);
        self.save_projects();
        self.renderer = None;
        self.window = None;
        self.start_model.take();
        for id in self.ui.runs.jobs.keys().copied().collect::<Vec<_>>() {
            self.remove_run(id);
        }
        for (_, pane) in std::mem::take(&mut self.panes) {
            self.retire_runtime(pane);
        }
        self.brain.shutdown();
        if let Some(rt) = self.rt.take() {
            // Only a full session shutdown joins pending cleanups, after the
            // window is gone. Detaching a window must leave its PTYs running.
            rt.block_on(async {
                self.memory.flush().await;
                while let Some(result) = self.retiring.join_next().await {
                    if let Err(e) = result {
                        tracing::warn!("退出时回收面板失败 {e}");
                    }
                }
            });
            rt.shutdown_background();
        }
    }
}

impl CockpitApp {
    fn dispatch_window_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested if self.session_name.is_some() => self.detach(),
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(focused) => {
                self.ui.window_focused = focused;
                self.sync_ime();
                if !focused { self.finish_float(true); self.ui.explorer.space_down=false;self.finish_resize(false); self.ui.ime_preedit = None; self.mods = ModifiersState::empty(); self.quit_armed = None; self.reorder = None; }
                if let Some(w) = &self.window { w.request_redraw(); }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.finish_float(true);
                self.memory.window_resized();
                let sf = (scale_factor as f32).clamp(1.0, 4.0);
                self.ui.scale_factor = sf;
                self.atlas.set_scale_factor(sf);
                if let Some(w) = &self.window {
                    let sz = w.inner_size();
                    self.ui.width = sz.width as f32 / sf;
                    self.ui.height = sz.height as f32 / sf;
                    if let Some(r) = self.renderer.as_mut() {
                        r.resize(sz.width, sz.height, sf);
                    }
                    w.request_redraw();
                }
            }
            WindowEvent::Resized(new_size) => {
                self.finish_float(true);
                self.memory.window_resized();
                self.finish_resize(false);
                self.reorder = None;
                let sf = self
                    .window
                    .as_ref()
                    .map(|w| (w.scale_factor() as f32).clamp(1.0, 4.0))
                    .unwrap_or(self.ui.scale_factor);
                self.ui.scale_factor = sf;
                self.ui.width = new_size.width as f32 / sf;
                self.ui.height = new_size.height as f32 / sf;
                if self.ui.width >= 820.0 {
                    self.ui.sidebar_narrow_open = false;
                }
                self.atlas.set_scale_factor(sf);
                if let Some(r) = self.renderer.as_mut() {
                    r.resize(new_size.width, new_size.height, sf);
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
            }
            WindowEvent::CursorLeft { .. } => {
                self.ui.hover_pos = None;
                if let Some(w) = &self.window { w.request_redraw(); }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let sf = self.ui.scale_factor.max(1.0);
                let pos = (position.x as f32 / sf, position.y as f32 / sf);
                self.ui.hover_pos = Some(pos);
                self.drag_float(pos);
                if let (Some(r), Some(ws)) = (&mut self.reorder, self.ui.motion.last_workspace) {
                    r.update_drag(pos, ws, self.mods.shift_key());
                }
                if let Some(d) = &self.drag {
                    let ratio = match d.axis {
                        Axis::Vertical => (pos.0 - d.split_rect[0]) / d.split_rect[2].max(1.0),
                        Axis::Horizontal => (pos.1 - d.split_rect[1]) / d.split_rect[3].max(1.0),
                    };
                    self.layout.set_split_ratio(&d.path, ratio);
                }
                if let Some(sel_pane) = self.selecting_pane {
                    if let Some((row, col)) = self.hit_cell_at(sel_pane, pos) {
                        if let Some(sel) = self.ui.selection.as_mut() {
                            sel.end = (row, col);
                        }
                    }
                }
                self.update_hover_cursor(pos);
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Middle && state == ElementState::Pressed {
                    if self.remote.is_none(){self.paste_primary();}
                    if let Some(w) = &self.window { w.request_redraw(); }
                } else if button == MouseButton::Left {
                    if state == ElementState::Pressed {
                        if let Some(pos) = self.ui.hover_pos {
                            if self.window_click(event_loop,pos){return;}
                            if self.remote.is_some(){
                                self.remote_click(pos);
                            }else{self.handle_click(pos);}
                        }
                    } else {
                        self.finish_float(false);
                        if let Some(r) = self.reorder.take() {
                            if let (Some(pos), Some(ws)) = (self.ui.hover_pos, self.ui.motion.last_workspace) {
                                if crate::ui::cockpit::point_in_rect(Some(pos), ws) {
                                    r.commit(&mut self.layout);
                                }
                            }
                        }
                        self.finish_resize(false);
                        self.finish_selection();
                        if let Some(pos) = self.ui.hover_pos {
                            self.update_hover_cursor(pos);
                        }
                    }
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::MouseWheel{delta,..} if self.remote.is_some()=>{
                let y=match delta {MouseScrollDelta::LineDelta(_,y)=>y, MouseScrollDelta::PixelDelta(p)=>p.y as f32};
                let r=self.remote.as_mut().unwrap();
                if let Some(side)=&r.side{
                    r.selected=r.selected.saturating_add_signed(if y>0.{-3}else{3}).min(side.rows.len().saturating_sub(1));
                }else{r.vt.scroll_lines(if y>0.{3}else{-3});}
                if let Some(w)=&self.window{w.request_redraw();}
            }
            WindowEvent::Ime(_) if self.ime_target.is_none() || self.ime_target != self.input_target() => {}
            WindowEvent::Ime(ime) if self.remote.is_some()=>{
                if self.ime_target==self.input_target() && self.ime_target.is_some(){
                    match ime{
                        Ime::Commit(text)=>{self.ui.ime_preedit=None; self.remote.as_mut().unwrap().input(text.as_bytes());}
                        Ime::Preedit(s,c)=>self.ui.ime_preedit=(!s.is_empty()).then_some((s,c)),
                        _=>{}
                    }
                    if let Some(w)=&self.window{w.request_redraw();}
                }
            }
            WindowEvent::MouseWheel {delta,..} if self.ui.palette.is_some()=>{
                let y=match delta {MouseScrollDelta::LineDelta(_,y)=>y, MouseScrollDelta::PixelDelta(p)=>p.y as f32};
                self.ui.palette.as_mut().unwrap().step(if y>0. {-1}else{1});
                if let Some(w)=&self.window{w.request_redraw();}
            }
            WindowEvent::MouseWheel { .. } | WindowEvent::Ime(_) if self.ui.menu_help.is_some() => {}
            WindowEvent::Ime(ime) if self.ui.agent_menu_open => {
                match ime {
                    Ime::Commit(s) => { self.ui.ime_preedit=None; self.launcher_input(&s); }
                    Ime::Preedit(s,c) => self.ui.ime_preedit=(!s.is_empty()).then_some((s,c)),
                    Ime::Disabled => self.ui.ime_preedit=None,
                    Ime::Enabled => {}
                }
                if let Some(w)=&self.window {w.request_redraw();}
            }
            WindowEvent::MouseWheel { delta, .. } if self.ui.runs.open && (self.ui.run_height()==0. || self.ui.hover_pos.is_some_and(|(_,y)|y>=self.ui.height-self.ui.run_height())) => {
                let d = match delta { MouseScrollDelta::LineDelta(_,y) => y, MouseScrollDelta::PixelDelta(p) => p.y as f32 };
                let passive=self.ui.runs.passive;
                if !self.scroll_run_console(if d>0. {3} else {-3}) {
                    self.run_action(runner::Action::Move(if d>0. {-1} else {1}));
                    if passive {self.ui.runs.blur();}
                }
                if let Some(w)=&self.window { w.request_redraw(); }
            }
            WindowEvent::Ime(Ime::Commit(text)) if self.ui.runs.input_id().is_some() => {
                self.write_run_input(text.as_bytes());
            }
            WindowEvent::MouseWheel { .. } | WindowEvent::Ime(_) if self.ui.settings.is_some() || self.ui.run_focused() => {}
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y.round() as i32 * 3,
                    MouseScrollDelta::PixelDelta(p) => {
                        ((p.y as f32) / (14.0 * self.ui.scale_factor.max(1.0))).round() as i32
                    }
                };
                if let Some(d)=&mut self.ui.explorer.dialog{
                    d.step(-lines.signum() as isize);
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.ui.projects.editor.is_none() && lines!=0 && self.ui.projects.selected.is_some(){
                    self.project_key(&Key::Named(if lines>0{NamedKey::ArrowUp}else{NamedKey::ArrowDown}),false,false,false);
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.ui.projects.editor.is_some(){return;}
                if self.ui.agent_menu_open {
                    self.launcher_step(-lines.signum() as isize);
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if self.ui.notices.open {
                    self.ui.notices.move_vertical(-lines.signum() as isize, self.ui.width >= 820.0);
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if let Some(p) = &mut self.ui.git_picker {
                    let preview = self.ui.hover_pos.is_some_and(|pos| self.hits.iter().any(|h|
                        matches!(h.target, HitTarget::GitDiff) && crate::ui::cockpit::point_in_rect(Some(pos), h.rect)));
                    if preview || p.full { p.pan(-lines, self.ui.height, self.ui.git_busy); } else { p.step(-lines.signum()); }
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if let Some(picker) = &mut self.ui.picker {
                    if lines != 0 {
                        picker.step(-lines.signum());
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                    return;
                }
                if self.ui.explorer.active {
                    self.ui.explorer.step(-lines.signum() as isize, &self.ui.shell_sidebar);
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                let over_sidebar = self
                    .ui
                    .hover_pos
                    .and_then(|pos| {
                        self.hits.iter().rev().find(|h| {
                            pos.0 >= h.rect[0]
                                && pos.0 <= h.rect[0] + h.rect[2]
                                && pos.1 >= h.rect[1]
                                && pos.1 <= h.rect[1] + h.rect[3]
                        })
                    })
                    .map(|h| {
                        matches!(
                            h.target,
                            HitTarget::SidebarArea
                                | HitTarget::SidebarDirOpen(_)
                                | HitTarget::SidebarFileSelect(_)
                        )
                    })
                    .unwrap_or(false);
                if over_sidebar {
                    let step_delta = if lines > 0 {
                        -(lines / 3).max(1) as isize
                    } else if lines < 0 {
                        ((-lines) / 3).max(1) as isize
                    } else {
                        0
                    };
                    let max_idx = self.ui.shell_sidebar.entries.len().saturating_sub(1);
                    let next = (self.ui.sidebar_scroll as isize + step_delta)
                        .clamp(0, max_idx as isize) as usize;
                    self.ui.sidebar_scroll = next;
                    let newly_loaded = self.ui.shell_sidebar.ensure_lazy_window(next, 24);
                    if !newly_loaded.is_empty() {
                        self.ui.motion.mark_lazy_loaded(&newly_loaded);
                    }
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                    return;
                }
                let target_pid = self
                    .ui
                    .hover_pos
                    .and_then(|pos| self.pane_at_pos(pos))
                    .unwrap_or(self.layout.focused);
                if let Some(rt) = self.panes.get_mut(&target_pid) {
                    rt.vt.scroll_lines(lines);
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::Ime(ime) if self.ui.palette.is_some()=>{
                match ime {
                    Ime::Commit(s)=>{self.ui.ime_preedit=None;self.ui.palette.as_mut().unwrap().type_text(&s);}
                    Ime::Preedit(s,c)=>self.ui.ime_preedit=(!s.is_empty()).then_some((s,c)),
                    _=>{}
                }
                if let Some(w)=&self.window{w.request_redraw();}
            }
            WindowEvent::Ime(_) if self.ui.help_overlay_open
                || self.ui.agent_menu_open || self.ui.settings.is_some() => {}
            WindowEvent::Ime(ime) if self.ui.projects.editor.is_some() => {
                match ime {
                    Ime::Commit(s)=>{self.ui.ime_preedit=None; self.ui.projects.editor.as_mut().unwrap().input(&s);}
                    Ime::Preedit(s,cur)=>self.ui.ime_preedit=(!s.is_empty()).then_some((s,cur)),
                    _=>{}
                }
                if let Some(w)=&self.window{w.request_redraw();}
            }
            WindowEvent::Ime(_) if self.ui.projects.selected.is_some()=>{}
            WindowEvent::Ime(ime) if self.ui.explorer.active => {
                if let Some(d)=&mut self.ui.explorer.dialog{
                    match ime{
                        Ime::Commit(text)=>{d.input(&text);self.ui.ime_preedit=None;}
                        Ime::Preedit(text,cur)=>self.ui.ime_preedit=(!text.is_empty()).then_some((text,cur)),
                        _=>{}
                    }
                    if let Some(w)=&self.window{w.request_redraw();}
                }else if let Ime::Commit(text) = ime {
                    if self.ui.explorer.query.is_some() {
                        self.ui.explorer.search(&text, &self.ui.shell_sidebar);
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                }
            }
            WindowEvent::Ime(_) if self.ui.notices.open => {}
            WindowEvent::Ime(ime) if self.ui.git_picker.is_some() => {
                if let (Ime::Commit(text), Some(p)) = (ime, &mut self.ui.git_picker) {
                    if !p.full {
                        p.query.push_str(&text);
                        p.filter(self.ui.shell_sidebar.git.as_ref());
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                }
            }
            WindowEvent::Ime(_) if self.ui.picker.is_some() => {}
            WindowEvent::Ime(ime) => {
                match ime {
                    Ime::Enabled => {}
                    Ime::Preedit(s, cur) => {
                        self.ui.ime_preedit = (!s.is_empty()).then_some((s, cur));
                    }
                    Ime::Commit(text) => {
                        self.ui.ime_preedit = None;
                        match self.ui.focus_target {
                            FocusTarget::CommandDock => {
                                let idx = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                self.ui.dock_text.insert_str(idx, &text);
                                self.ui.dock_cursor_byte = idx + text.len();
                                self.refresh_live_route_hint();
                            }
                            FocusTarget::PaneTerminal(pid) => {
                                if let Some(rt) = self.panes.get_mut(&pid) {
                                    rt.vt.scroll_to_bottom();
                                    rt.pty.write_bytes(text.as_bytes());
                                }
                            }
                        }
                    }
                    Ime::Disabled => {
                        self.ui.ime_preedit = None;
                    }
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { is_synthetic: true, .. } => {}
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    if matches!(event.logical_key,Key::Named(NamedKey::Space)) || matches!(&event.logical_key,Key::Character(c) if c==" "){
                        self.ui.explorer.space_down=false;
                    }
                    return;
                }
                if self.remote.is_some(){
                    self.remote_key(&event);
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.ui.explorer.dialog.is_some(){
                    self.file_dialog_key(&event.logical_key,event.repeat);
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.float_drag.is_some(){
                    if matches!(event.logical_key,Key::Named(NamedKey::Escape)){
                        self.finish_float(true);
                        if let Some(w)=&self.window {w.request_redraw();}
                    }
                    return;
                }
                if self.drag.is_some() {
                    if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                        self.finish_resize(true);
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                    return;
                }
                // Only an explicitly requested manual close owns terminal Enter.
                // A late inference response must never intercept terminal typing.
                if self.manual_close_pending() {
                    if !event.repeat && self.mods.is_empty() {
                        match event.logical_key {
                            Key::Named(NamedKey::Enter) => self.confirm_inline_banner(false),
                            Key::Named(NamedKey::Escape) => self.cancel_dock_queue(),
                            _ => {}
                        }
                    }
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if self.reorder.is_some() && matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                    self.reorder = None;
                    if let Some(pos) = self.ui.hover_pos { self.update_hover_cursor(pos); }
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                let alt = self.mods.alt_key();
                let ctrl = self.mods.control_key();
                let shift = self.mods.shift_key();
                let key = &event.logical_key;
                let surface = self.surface();
                let quit = self.mods == (ModifiersState::CONTROL | ModifiersState::SHIFT)
                    && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("q"));
                if !quit && !matches!(key, Key::Named(NamedKey::Control | NamedKey::Shift)) {
                    self.quit_armed = None;
                }
                if self.ui.palette.is_some() {
                    self.palette_key(key,event.repeat);
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.run_console_key(&event) {
                    if let Some(w)=&self.window { w.request_redraw(); }
                    return;
                }
                if let Some(menu)=crate::ui::menu::Menu::current(&self.ui) {
                    let toggle=menu.help_key(&self.ui,key,self.mods);
                    let open=self.ui.menu_help==Some(menu);
                    if toggle || open {
                        if event.repeat {return;}
                        let dismiss=toggle || matches!(key, Key::Named(NamedKey::Escape));
                        if !dismiss && !menu.help_action(&self.ui,&self.layout,key,self.mods) {return;}
                        self.ui.menu_help=if open {None}else{Some(menu)};
                        if let Some(w)=&self.window {w.request_redraw();}
                        if dismiss {return;}
                    }
                }
                if self.ui.run_focused() {
                    self.run_key(key, event.repeat);
                    if let Some(w)=&self.window { w.request_redraw(); }
                    return;
                }
                if surface == Surface::Help {
                    if !event.repeat && (shortcuts::help(key, self.mods) || matches!(key, Key::Named(NamedKey::Escape))) {
                        self.ui.help_overlay_open = false;
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                    return;
                }
                if !shortcuts::accepts(surface, key, self.mods) {
                    if surface == Surface::Workspace {
                        if let FocusTarget::PaneTerminal(id) = self.ui.focus_target {
                            self.forward_terminal_key(id, &event);
                        }
                    }
                    return;
                }
                if self.ui.settings.is_some() {
                    self.settings_key(&event.logical_key, event.repeat);
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }

                if self.ui.projects.editor.is_some() {
                    self.editor_key(&event.logical_key,ctrl,event.repeat);
                    if self.ui.projects.editor.is_none(){self.ui.ime_preedit=None;}
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.handle_launcher_shortcuts(&event) {
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if surface==Surface::Explorer && self.mods==ModifiersState::CONTROL && matches!(key, Key::Character(c) if c=="f") && self.ui.explorer.dialog.is_none() {
                    if !event.repeat { self.open_palette(true); }
                    if let Some(w)=&self.window {w.request_redraw();}
                    return;
                }
                if surface==Surface::Workspace && self.mods==ModifiersState::ALT && matches!(key, Key::Character(c) if c=="o") {
                    if !event.repeat{self.choose_host();}
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if surface == Surface::Workspace && alt && !ctrl && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("r")) {
                    if !event.repeat { self.run_action(if shift {runner::Action::Start} else if self.ui.runs.open {runner::Action::Cancel} else {runner::Action::Open}); }
                    if let Some(w)=&self.window { w.request_redraw(); }
                    return;
                }
                if alt && shift && self.session_name.is_some()
                    && matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("d")) {
                    self.detach();
                    return;
                }
                if quit {
                    if !event.repeat {
                        if self.quit_armed.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
                            event_loop.exit();
                        } else {
                            self.quit_armed = Some(Instant::now());
                            if let Some(w) = &self.window { w.request_redraw(); }
                        }
                    }
                    return;
                }
                if self.project_key(&event.logical_key, alt, shift, event.repeat) || self.explorer_key(&event.logical_key, alt, ctrl, event.repeat) || self.notice_key(&event.logical_key, alt, shift, event.repeat) || self.git_key(&event.logical_key, alt, event.repeat) || self.picker_key(&event.logical_key, alt, event.repeat) {
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }

                // F1 快捷帮助
                if shortcuts::help(key, self.mods) {
                    if event.repeat { return; }
                    self.ui.help_overlay_open = !self.ui.help_overlay_open;
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }

                // 终端字号缩放 Ctrl+= / Ctrl+- / Ctrl+0
                if ctrl && !alt {
                    if let Key::Character(c) = &event.logical_key {
                        if c == "=" || c == "+" {
                            self.scale_terminal_font(1.0);
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        if c == "-" {
                            self.scale_terminal_font(-1.0);
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        if c == "0" && !shift {
                            self.reset_terminal_font();
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                    }
                }

                if matches!(self.ui.focus_target,FocusTarget::PaneTerminal(_)) {
                    if self.mods.is_empty() && matches!(event.logical_key,Key::Named(NamedKey::F2)) {
                        if !event.repeat {self.edit_pane(self.layout.focused);}
                        if let Some(w)=&self.window{w.request_redraw();}
                        return;
                    }
                    if alt && shift && matches!(&event.logical_key,Key::Character(c) if c.eq_ignore_ascii_case("f")){
                        if !event.repeat {self.fork_selected(self.layout.focused);}
                        if let Some(w)=&self.window{w.request_redraw();}
                        return;
                    }
                }
                if self.mods == ModifiersState::CONTROL && matches!(&event.logical_key, Key::Character(c) if c == ",") {
                    if !event.repeat { self.open_settings(); }
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                // 全局 Alt 快捷键
                if alt {
                    match &event.logical_key {
                        Key::Named(NamedKey::Space) => {
                            if event.repeat { return; }
                            if !self.model_enabled() {
                                self.open_palette(false);
                                if let Some(w)=&self.window{w.request_redraw();}
                                return;
                            }
                            self.ui.focus_target = match self.ui.focus_target {
                                FocusTarget::CommandDock => FocusTarget::PaneTerminal(self.layout.focused),
                                FocusTarget::PaneTerminal(_) => FocusTarget::CommandDock,
                            };
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        Key::Character(c) => {
                            let low = c.to_ascii_lowercase();
                            if event.repeat && matches!(low.as_str(), "b" | "z" | "q") { return; }
                            if low == "q" {
                                self.ui.set_sidebar_open(true);
                                self.ui.help_overlay_open = false;
                                self.telemetry.trigger_refresh(true);
                                self.show_toast("已刷新当前 Agent 额度", 0x34D399);
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            if low == "b" {
                                self.ui.toggle_sidebar();
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            if low == "z" {
                                self.toggle_zoom();
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            if self.pane_direction_key(key,event.repeat) {
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            if let Ok(n) = low.parse::<u32>() {
                                if (1..=9).contains(&n) && self.layout.contains(PaneId(n)) {
                                    self.choose_pane(PaneId(n));
                                    if let Some(w) = &self.window { w.request_redraw(); }
                                    return;
                                }
                            }
                        }
                        _ => {}
                    }
                }

                // 全局 Ctrl+Shift 面板与剪贴板快捷键
                if ctrl && shift {
                    if let Key::Character(c) = &event.logical_key {
                        let low = c.to_ascii_lowercase();
                        if event.repeat && matches!(low.as_str(), "n" | "d" | "e" | "w" | "b" | "v") { return; }
                        match low.as_str() {
                            "n" | "d" | "e" => {
                                self.split_shell(match low.as_str() {
                                    "d" => Some(Dir::Right),
                                    "e" => Some(Dir::Down),
                                    _ => None,
                                });
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            "w" => {
                                self.request_close_pane(self.layout.focused);
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            "b" => {
                                self.ui.toggle_sidebar();
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            "c" => {
                                if self.copy_selection() {
                                    if let Some(w) = &self.window { w.request_redraw(); }
                                }
                                return;
                            }
                            "v" => {
                                self.paste_from_clipboard();
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            _ => {}
                        }
                    }
                }

                // 焦点分支处理
                match self.ui.focus_target {
                    FocusTarget::PaneTerminal(pid) => {
                        if self.mods == ModifiersState::SHIFT {
                            match &event.logical_key {
                                Key::Named(NamedKey::PageUp) => {
                                    if let Some(rt) = self.panes.get_mut(&pid) {
                                        let step = (rt.vt.rows() as i32 / 2).max(4);
                                        rt.vt.scroll_lines(step);
                                        if let Some(w) = &self.window { w.request_redraw(); }
                                    }
                                    return;
                                }
                                Key::Named(NamedKey::PageDown) => {
                                    if let Some(rt) = self.panes.get_mut(&pid) {
                                        let step = (rt.vt.rows() as i32 / 2).max(4);
                                        rt.vt.scroll_lines(-step);
                                        if let Some(w) = &self.window { w.request_redraw(); }
                                    }
                                    return;
                                }
                                _ => {}
                            }
                        }
                        if matches!(event.logical_key, Key::Named(NamedKey::Escape))
                            && self.ui.help_overlay_open
                        {
                            self.ui.help_overlay_open = false;
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        self.forward_terminal_key(pid, &event);
                    }
                    FocusTarget::CommandDock => {
                        if matches!(event.logical_key, Key::Named(NamedKey::Escape))
                            && (self.ui.inferring || !self.dock_queue.is_empty())
                        {
                            self.cancel_dock_queue();
                            self.show_toast("已取消待执行操作", 0xDB6D28);
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        if self.ui.inline_banner.is_some() {
                            match &event.logical_key {
                                Key::Named(NamedKey::Enter) => {
                                    if !matches!(
                                        self.ui.inline_banner,
                                        Some(InlineBanner::Blocked { .. })
                                    ) {
                                        self.confirm_inline_banner(ctrl);
                                        if let Some(w) = &self.window { w.request_redraw(); }
                                        return;
                                    }
                                }
                                Key::Named(NamedKey::Escape) => {
                                    self.cancel_dock_queue();
                                    self.ui.agent_menu_open = false;
                                    self.ui.help_overlay_open = false;
                                    if let Some(w) = &self.window { w.request_redraw(); }
                                    return;
                                }
                                Key::Character(ch) => {
                                    if let Some(InlineBanner::PendingFix { candidates, .. }) = &self.ui.inline_banner {
                                        if let Ok(idx) = ch.parse::<usize>() {
                                            if idx >= 1 && idx <= candidates.len() {
                                                self.ui.dock_text = candidates[idx - 1].clone();
                                                self.ui.dock_cursor_byte = self.ui.dock_text.len();
                                                self.ui.inline_banner = None;
                                                self.refresh_live_route_hint();
                                                if let Some(w) = &self.window { w.request_redraw(); }
                                                return;
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }

                        let mut text_edited = false;
                        match &event.logical_key {
                            Key::Named(NamedKey::Tab) => {
                                self.ui.input_mode = self.ui.input_mode.cycle();
                                self.refresh_live_route_hint();
                            }
                            Key::Named(NamedKey::Escape) => {
                                self.ui.agent_menu_open = false;
                                self.ui.help_overlay_open = false;
                                self.ui.focus_target = FocusTarget::PaneTerminal(self.layout.focused);
                            }
                            Key::Named(NamedKey::Enter) => {
                                if !event.repeat { self.submit_dock_input(); }
                            }
                            Key::Named(NamedKey::ArrowUp) => {
                                if !self.dock_history.is_empty() {
                                    let next_idx = match self.dock_history_idx {
                                        None => {
                                            self.dock_draft = self.ui.dock_text.clone();
                                            self.dock_history.len() - 1
                                        }
                                        Some(0) => 0,
                                        Some(i) => i - 1,
                                    };
                                    self.dock_history_idx = Some(next_idx);
                                    self.ui.dock_text = self.dock_history[next_idx].clone();
                                    self.ui.dock_cursor_byte = self.ui.dock_text.len();
                                    text_edited = true;
                                }
                            }
                            Key::Named(NamedKey::ArrowDown) => {
                                if let Some(idx) = self.dock_history_idx {
                                    if idx + 1 < self.dock_history.len() {
                                        let next_idx = idx + 1;
                                        self.dock_history_idx = Some(next_idx);
                                        self.ui.dock_text = self.dock_history[next_idx].clone();
                                    } else {
                                        self.dock_history_idx = None;
                                        self.ui.dock_text = self.dock_draft.clone();
                                    }
                                    self.ui.dock_cursor_byte = self.ui.dock_text.len();
                                    text_edited = true;
                                }
                            }
                            Key::Named(NamedKey::Home) => {
                                self.ui.dock_cursor_byte = 0;
                            }
                            Key::Named(NamedKey::End) => {
                                self.ui.dock_cursor_byte = self.ui.dock_text.len();
                            }
                            Key::Named(NamedKey::Delete) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                if cur < self.ui.dock_text.len() {
                                    if let Some(ch) = self.ui.dock_text[cur..].chars().next() {
                                        self.ui.dock_text.replace_range(cur..cur + ch.len_utf8(), "");
                                        text_edited = true;
                                    }
                                }
                            }
                            Key::Named(NamedKey::Backspace) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                if cur > 0 {
                                    let prev = self.ui.dock_text[..cur]
                                        .char_indices()
                                        .next_back()
                                        .map(|(i, _)| i)
                                        .unwrap_or(0);
                                    self.ui.dock_text.replace_range(prev..cur, "");
                                    self.ui.dock_cursor_byte = prev;
                                    text_edited = true;
                                }
                            }
                            Key::Named(NamedKey::ArrowLeft) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                if cur > 0 {
                                    self.ui.dock_cursor_byte = self.ui.dock_text[..cur]
                                        .char_indices()
                                        .next_back()
                                        .map(|(i, _)| i)
                                        .unwrap_or(0);
                                }
                            }
                            Key::Named(NamedKey::ArrowRight) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                if cur < self.ui.dock_text.len() {
                                    if let Some(ch) = self.ui.dock_text[cur..].chars().next() {
                                        self.ui.dock_cursor_byte = cur + ch.len_utf8();
                                    }
                                }
                            }
                            Key::Named(NamedKey::Space) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                self.ui.dock_text.insert(cur, ' ');
                                self.ui.dock_cursor_byte = cur + 1;
                                text_edited = true;
                            }
                            Key::Character(s) if !ctrl && !alt => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                self.ui.dock_text.insert_str(cur, s);
                                self.ui.dock_cursor_byte = cur + s.len();
                                text_edited = true;
                            }
                            Key::Character(s) if ctrl && !alt => match s.to_ascii_lowercase().as_str() {
                                "u" => {
                                    self.ui.dock_text.clear();
                                    self.ui.dock_cursor_byte = 0;
                                    text_edited = true;
                                }
                                "a" => self.ui.dock_cursor_byte = 0,
                                "e" => self.ui.dock_cursor_byte = self.ui.dock_text.len(),
                                "k" => {
                                    let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                    self.ui.dock_text.truncate(cur);
                                    text_edited = true;
                                }
                                "w" => {
                                    let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                    let prefix = self.ui.dock_text[..cur].trim_end();
                                    let cut = prefix
                                        .char_indices()
                                        .rev()
                                        .find(|(_, c)| c.is_whitespace())
                                        .map(|(i, c)| i + c.len_utf8())
                                        .unwrap_or(0);
                                    self.ui.dock_text.replace_range(cut..cur, "");
                                    self.ui.dock_cursor_byte = cut;
                                    text_edited = true;
                                }
                                "v" => self.paste_from_clipboard(),
                                _ => {}
                            },
                            _ => {}
                        }
                        if text_edited {
                            self.refresh_live_route_hint();
                        }
                    }
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.drain_pty_and_events();
                self.redraw();
                if self.remote.is_none() && self.is_any_animating() {
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
            _ => {}
        }
    }

}
