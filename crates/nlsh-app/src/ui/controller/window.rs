use super::*;

// A preedit reported by XIM belongs to the field where it started.
// winit delivers an empty preedit immediately before the final commit.
#[derive(Default)]
pub(super) struct XimComposition {
    active: bool,
    discard: bool,
}

impl XimComposition {
    fn changed_target(&mut self) {
        self.discard |= self.active;
    }

    pub(super) fn accept(&mut self, ime: &Ime, editable: bool) -> bool {
        match ime {
            Ime::Preedit(text, _) => {
                if !self.active && !text.is_empty() { self.discard = !editable; }
                self.active = !text.is_empty();
                !self.discard
            }
            Ime::Commit(_) => {
                self.active = false;
                !std::mem::take(&mut self.discard)
            }
            Ime::Enabled | Ime::Disabled => {
                *self = Self::default();
                true
            }
        }
    }
}

#[test]
fn xim_drops_a_previous_fields_composition_only() {
    let mut xim = XimComposition::default();
    let pre = |s: &str| Ime::Preedit(s.into(), None);
    assert!(xim.accept(&pre("n"), true));
    xim.changed_target();
    assert!(!xim.accept(&pre("ni"), true));
    assert!(!xim.accept(&pre(""), true));
    assert!(!xim.accept(&Ime::Commit("你".into()), true));
    assert!(xim.accept(&pre("hao"), true));
    assert!(xim.accept(&pre(""), true));
    assert!(xim.accept(&Ime::Commit("好".into()), true));
}

impl CockpitApp {
    pub(super) fn is_sidebar_animating(&self) -> bool {
        let agent = self
            .registry
            .get(self.layout.focused)
            .map(|r| r.agent)
            .unwrap_or(AgentKind::Shell);
        let target_q = if agent.is_agent() { 1.0 } else { 0.0 };
        let target_w = self.ui.sidebar_target();
        (target_q - self.ui.sidebar_quota_progress).abs() >= 0.004
            || (target_w - self.ui.sidebar_width_anim).abs() >= 0.5
    }

    pub(super) fn is_any_animating(&self) -> bool {
        self.is_sidebar_animating() || self.ui.motion.is_active()
    }

    pub(super) fn advance_ui_animations(&mut self) -> bool {
        let dt = self
            .last_anim_tick
            .elapsed()
            .as_secs_f32()
            .clamp(0.001, 0.033);
        self.last_anim_tick = Instant::now();

        let focused_rec = self.registry.get(self.layout.focused);
        let agent = focused_rec.map(|r| r.agent).unwrap_or(AgentKind::Shell);
        if agent.is_agent() {
            self.ui.sidebar_last_agent = Some(agent);
        }

        let target_q = if agent.is_agent() { 1.0 } else { 0.0 };
        let k_q = 1.0 - (-dt * 14.0).exp();
        if (target_q - self.ui.sidebar_quota_progress).abs() < 0.004 {
            self.ui.sidebar_quota_progress = target_q;
            if target_q == 0.0 {
                self.ui.sidebar_last_agent = None;
            }
        } else {
            self.ui.sidebar_quota_progress += (target_q - self.ui.sidebar_quota_progress) * k_q;
        }

        let target_w = self.ui.sidebar_target();
        if self.ui.sidebar_width_anim <= 0.0 {
            self.ui.sidebar_width_anim = target_w;
        } else {
            let k_w = 1.0 - (-dt * 16.0).exp();
            if (target_w - self.ui.sidebar_width_anim).abs() < 0.5 {
                self.ui.sidebar_width_anim = target_w;
            } else {
                self.ui.sidebar_width_anim += (target_w - self.ui.sidebar_width_anim) * k_w;
            }
        }

        let win_w = self.ui.width.max(360.0);
        let win_h = self.ui.height.max(260.0);
        let effective_expanded = target_w > SIDEBAR_SQUASHED_W;
        let quota_agent = if agent.is_agent() {
            Some(agent)
        } else if self.ui.sidebar_quota_progress > 0.01 {
            self.ui.sidebar_last_agent.filter(|a| a.is_agent())
        } else {
            None
        };
        let quota_windows: Vec<u8> = quota_agent
            .and_then(|ag| self.telemetry_snap.quotas.get(&ag))
            .map(|q| q.windows.iter().take(4).map(|w| w.used_percent).collect())
            .unwrap_or_default();
        let focused_rec = self.registry.get(self.layout.focused);
        let target_quota_h = quota_agent
            .map(|ag| {
                crate::ui::sidebar::estimate_single_agent_quota_h_for(
                    ag,
                    focused_rec,
                    &self.telemetry_snap,
                )
            })
            .unwrap_or(0.0);
        let target_disk_pct = self
            .ui
            .shell_sidebar
            .current_disk
            .as_ref()
            .map(|d| d.used_percent);
        let visible_paths: Vec<PathBuf> = self
            .ui
            .shell_sidebar
            .entries
            .iter()
            .take(12)
            .map(|e| e.full_path.clone())
            .collect();
        let sb_active = self.ui.motion.step_sidebar(
            dt,
            effective_expanded,
            agent,
            &quota_windows,
            target_quota_h,
            target_disk_pct,
            self.ui.sidebar_scroll,
            &visible_paths,
        );

        let is_tui_sleep = matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_))
            && (self.ui.locked_panes.contains(&self.layout.focused) || focused_rec.is_some_and(|r| r.is_busy_interactive()));
        let dock_h = self.ui.dock_height(is_tui_sleep)+self.ui.run_height();
        let sidebar_w = self.ui.sidebar_width();
        let ws = compute_workspace_rect(win_w, win_h, sidebar_w, dock_h);
        // Use the final sidebar width and ignore transient banners. Keep at least
        // 26 columns and six rows after the header, padding and pane gaps.
        let target = compute_workspace_rect(win_w, win_h, target_w, self.ui.dock_height(false)+self.ui.run_height());
        self.layout.set_min_tile(
            (26. * self.atlas.mono_cell_w + 28. + PANE_GAP).ceil() / target[2],
            (6. * self.atlas.mono_line_h + PANE_HEADER_H + 21. + PANE_GAP).ceil() / target[3],
        );
        if self.reorder.as_ref().is_some_and(|r| !r.valid(&self.layout)) {
            self.reorder = None;
        }
        self.ui.motion.lifted = self.reorder.as_mut().and_then(|r| r.update_drag(self.ui.hover_pos?, ws, self.mods.shift_key()));
        let preview = self.reorder.as_ref().and_then(Reorder::preview).unwrap_or(&self.layout);
        let snap = preview.snapshot();
        let ws_active = self.ui.motion.step_workspace(
            dt,
            self.ui.dragging_divider || self.float_drag.is_some(),
            preview,
            &snap,
            &self.registry,
            ws,
        );
        let menu_active = crate::ui::menu::Motion::tick(&mut self.ui, dt);
        self.ui.motion.set_active(sb_active || ws_active || menu_active);

        self.is_any_animating()
    }

    pub(super) fn input_target(&self) -> Option<(Surface, FocusTarget)> {
        if self.ui.menu_help.is_some() || !self.ui.window_focused || self.manual_close_pending() { return None; }
        let surface = self.surface();
        if let Some(id)=self.ui.runs.input_id(){return Some((surface,FocusTarget::PaneTerminal(id)));}
        match surface {
            Surface::Remote if self.remote.as_ref().is_some_and(|r|r.interactive())=>Some((surface,FocusTarget::CommandDock)),
            Surface::Workspace => Some((surface, self.ui.focus_target)),
            Surface::Palette | Surface::Editor | Surface::Launcher => Some((surface, FocusTarget::CommandDock)),
            Surface::Git if self.ui.git_picker.as_ref().is_some_and(|p| !p.full) =>
                Some((surface, FocusTarget::CommandDock)),
            Surface::Explorer if self.ui.explorer.query.is_some() || self.ui.explorer.dialog.as_ref().is_some_and(|d|d.kind==file_ops::Kind::Rename) =>
                Some((surface, FocusTarget::CommandDock)),
            _ => None,
        }
    }

    pub(super) fn sync_ime(&mut self) {
        self.sync_input_target(false);
    }

    pub(super) fn sync_input_target(&mut self, was_composing: bool) {
        let target = self.input_target();
        if target == self.ime_target { return; }
        let composing = self.ui.ime_preedit.take().is_some() || was_composing;
        if let Some(xim) = &mut self.xim {
            xim.changed_target();
        } else if let Some(win) = &self.window {
            if self.ime_target.is_some() && (target.is_none() || composing) {
                win.set_ime_allowed(false);
            }
            if target.is_some() && (self.ime_target.is_none() || composing) {
                win.set_ime_allowed(true);
            }
        }
        self.ime_target = target;
    }

    pub(super) fn redraw(&mut self) {
        self.sync_ime();
        if self.remote.is_some(){self.draw_remote();return;}
        if self.ui.window_focused && !self.ui.notices.open && self.ui.git_picker.is_none() && self.ui.picker.is_none() {
            self.ui.notices.focus_read(self.layout.focused);
        }
        self.sync_notice_board();
        self.ui.queued_inputs = self.dock_queue.len();
        self.refresh_sidebar_if_needed(false);
        self.refresh_diff();
        self.advance_ui_animations();
        let Some(window) = self.window.clone() else { return };
        self.ui.window_maximized=window.is_maximized();
        let scope = (self.layout.pane_count()!=self.panes.len()).then(||self.scoped_registry());
        self.refresh_run_console();
        let Some(renderer) = self.renderer.as_mut() else { return };

        let visible = self.layout.snapshot().visible_panes;
        let grids = &mut self.grids;
        grids.retain(|id, _| visible.iter().any(|(pid, _)| pid == id));
        for (pid, _) in visible {
            if let Some(rt) = self.panes.get_mut(&pid) {
                rt.vt.refresh_grid(grids.entry(pid).or_default());
            }
        }
        let now_ms = now_unix_ms();
        self.ui.starting.retain(|id, start| {
            now_ms.saturating_sub(*start) < 3000 && grids.get(id).is_none_or(|grid| {
                !grid.cells.iter().any(|cell| !cell.ch.is_whitespace())
            })
        });
        self.ui.anim_phase = self.start_time.elapsed().as_secs_f32();

        let mut out = render_cockpit(
            &mut self.atlas,
            &self.layout,
            scope.as_ref().unwrap_or(&self.registry),
            grids,
            &self.telemetry_snap,
            &self.ui,
            now_ms,
        );
        if self.quit_armed.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            let layer = out.draw_list.add_layer(None);
            let w = (self.ui.width - 20.).min(420.);
            let x = (self.ui.width - w) * 0.5;
            layer.push_rounded_rect(x, 10., w, 42., 8., crate::render::theme::rgba_hex(0x512329, 1.), 0., [0.;4]);
            layer.push_text(&mut self.atlas, "再次按 Ctrl+Shift+Q 结束会话及所有任务，其他键取消",
                x+14., 23., 12., 0xFFE6DF, 1., false, true, Some(w-28.));
        }
        self.hits = out.hits;
        self.pane_body_rects = out.pane_body_rects;
        for (pid, cols, rows) in out.pane_grid_sizes {
            let changed = self
                .last_pane_sizes
                .iter()
                .find(|(id, _, _)| *id == pid)
                .map(|(_, c, r)| *c != cols || *r != rows)
                .unwrap_or(true);
            if changed {
                if let Some(rt) = self.panes.get_mut(&pid) {
                    rt.vt.resize(cols, rows);
                    rt.pty.resize(cols, rows);
                }
            }
            if let Some(entry) = self.last_pane_sizes.iter_mut().find(|(id, _, _)| *id == pid) {
                entry.1 = cols;
                entry.2 = rows;
            } else {
                self.last_pane_sizes.push((pid, cols, rows));
            }
        }

        if self.ime_target.is_some() {
            window.set_ime_cursor_area(
                LogicalPosition::new(out.ime_cursor_rect[0], out.ime_cursor_rect[1]),
                LogicalSize::new(out.ime_cursor_rect[2], out.ime_cursor_rect[3]),
            );
        }

        let clear = crate::render::theme::rgba_hex(crate::render::theme::BG_L0, 1.0);
        if let Err(e) = renderer.render(
            &mut self.atlas,
            &out.draw_list,
            [clear[0] as f64, clear[1] as f64, clear[2] as f64],
        ) {
            tracing::warn!("GPU 渲染帧错误: {e}");
        }
        if let Some(tx)=self.start_model.take() {let _=tx.send(());}
    }
    pub(super) fn detach(&mut self) {
        self.remote=None;
        self.parked.clear();
        self.resume_after_menu=None;
        self.remote_hits.clear();
        self.finish_float(true);
        self.finish_resize(false);
        self.save_projects();
        self.reorder = None;
        self.ui.window_focused = false;
        self.ui.hover_pos = None;
        self.ui.ime_preedit = None;
        self.ui.dragging_divider = false;
        self.mods = ModifiersState::empty();
        self.drag = None;
        self.selecting_pane = None;
        self.quit_armed = None;
        self.renderer = None;
        self.window = None;
        self.atlas.release_cache();
        self.grids.clear();
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if let Some(rt) = &self.rt {
            // Return free renderer allocations without blocking the event loop.
            // SAFETY: glibc synchronizes heap arenas, no pointers are passed.
            rt.spawn_blocking(|| unsafe { libc::malloc_trim(0); });
        }
        self.hits.clear();
        self.ui.motion.reset_workspace();
    }

    pub(super) fn attach(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        if let Some(win) = &self.window {
            win.set_minimized(false);
            win.focus_window();
            win.request_redraw();
            return Ok(());
        }
        let mut title = "nlsh-gui — Multi-Agent Terminal Cockpit".to_string();
        if let Some(name) = &self.session_name {
            title.push_str(&format!("  ·  {name}"));
        }
        let attrs = crate::ui::desktop::attributes()
            .with_title(title)
            .with_decorations(false)
            .with_min_inner_size(LogicalSize::new(360.,260.))
            .with_maximized(self.memory.maximized())
            .with_inner_size(self.memory.initial_size(&self.ui));
        let win = Arc::new(event_loop.create_window(attrs)?);
        // On X11 winit destroys the focused XIC when IME is toggled. The
        // replacement may never receive FocusIn until the window is refocused.
        self.xim = winit::platform::x11::ActiveEventLoopExtX11::is_x11(event_loop)
            .then(XimComposition::default);
        if self.xim.is_some() { win.set_ime_allowed(true); }
        let renderer = WgpuRenderer::new(Arc::clone(&win))?;
        self.ui.window_focused = win.has_focus();
        self.ime_target = None;
        let sf = (win.scale_factor() as f32).clamp(1.0, 4.0);
        let sz = win.inner_size();
        self.ui.scale_factor = sf;
        self.ui.width = sz.width as f32 / sf;
        self.ui.height = sz.height as f32 / sf;
        self.ui.sync_sidebar_width();
        self.memory.window_resized();
        self.atlas.set_scale_factor(sf);
        // 新渲染器的纹理为空，即使缩放比例没变也要重新上传字形。
        self.atlas.dirty = true;
        self.window = Some(win.clone());
        self.renderer = Some(renderer);
        self.last_anim_tick = Instant::now();
        self.refresh_sidebar_if_needed(true);
        if let Some(ms) = self.auto_exit_ms.take() {
            let p = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                let _ = p.send_event(UserEvent::Quit);
            });
        }
        win.request_redraw();
        Ok(())
    }

    pub(super) fn session_request(&mut self, event_loop: &ActiveEventLoop, action: Action) -> Result<String> {
        match action {
            Action::Attach => self.attach(event_loop)?,
            Action::Detach if self.window.is_some() => self.detach(),
            Action::Quit => {
                event_loop.exit();
                return Ok("正在结束会话".into());
            }
            _ => {}
        }
        let state = if self.window.is_some() { "窗口已打开" } else { "后台运行" };
        Ok(format!("{state}  PID {}  {} 个面板", std::process::id(), self.panes.len()))
    }
}
