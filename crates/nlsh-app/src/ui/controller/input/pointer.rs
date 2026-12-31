use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn window_click(&mut self,event_loop:&ActiveEventLoop,pos:(f32,f32))->bool {
        let Some(w)=&self.window else{return false};
        let previous=self.title_click.take();
        if let Some((edge,_))=crate::ui::chrome::edge(&self.ui,pos){
            let _=w.drag_resize_window(edge);
            return true;
        }
        if pos.1>=TOP_BAR_H{return false;}
        if let Some(i)=crate::ui::chrome::button(&self.ui,pos){
            match i {
                0=>w.set_minimized(true),
                1=>w.set_maximized(!w.is_maximized()),
                _ if self.session_name.is_some()=>self.detach(),
                _=>event_loop.exit(),
            }
            return true;
        }
        if self.surface()!=Surface::Workspace || self.ui.menu_help.is_some() ||
            self.hits.iter().any(|h|crate::ui::cockpit::point_in_rect(Some(pos),h.rect)){return false;}
        if previous.is_some_and(|(at,p)|at.elapsed()<Duration::from_millis(410) && (p.0-pos.0).hypot(p.1-pos.1)<5.){
            w.set_maximized(!w.is_maximized());
        }else{
            self.title_click=Some((Instant::now(),pos));
            let _=w.drag_window();
        }
        true
    }

    pub(in crate::ui::controller) fn handle_click(&mut self, pos: (f32, f32)) {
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
            .map(|h| h.target.clone());

        if self.ui.palette.is_some() {
            match hit {
                Some(HitTarget::Palette(Some(i)))=>self.palette_choose(i),
                Some(HitTarget::Palette(None))=>{},
                _=>self.close_palette(),
            }
            return;
        }
        if self.ui.explorer.dialog.is_some(){
            if let Some(HitTarget::FileConfirm(yes))=hit{self.confirm_file_action(yes);}
            return;
        }
        if let Some(menu)=self.ui.menu_help.take(){
            if menu==crate::ui::menu::Menu::Projects && self.ui.projects.selected.is_some() {
                if let Some(HitTarget::ProjectEdit(command))=hit {
                    let key=if command=="Enter"{Key::Named(NamedKey::Enter)}else{Key::Character(command.into())};
                    self.project_key(&key,false,false,false);
                }
            }
            return;
        }
        if matches!(hit,Some(HitTarget::MenuHelp)) {
            self.ui.menu_help = crate::ui::menu::Menu::current(&self.ui);
            return;
        }
        if self.ui.projects.editor.is_some(){return;}
        if self.manual_close_pending() {
            match hit {
                Some(HitTarget::BannerConfirm) => self.confirm_inline_banner(false),
                Some(HitTarget::BannerCancel) => self.cancel_dock_queue(),
                _ => {}
            }
            return;
        }
        if self.ui.run_focused() {
            if self.ui.run_height()>0. && !matches!(hit,Some(HitTarget::Run(_))) {
                self.ui.runs.blur();
            } else {
                self.run_action(match hit { Some(HitTarget::Run(a)) => a, _ => runner::Action::Cancel });
                return;
            }
        }
        if self.ui.settings.is_some() {
            if let Some(HitTarget::Setting(i)) = hit { self.adjust_settings(i); }
            return;
        }
        if self.ui.projects.selected.is_some() {
            match hit {
                Some(HitTarget::ProjectRow(i)) => self.choose_project(i),
                Some(HitTarget::Hosts) => {
                    self.ui.projects.selected=None;
                    self.choose_host();
                }
                _ => self.ui.projects.selected = None,
            }
            return;
        }
        if self.ui.notices.open {
            match hit {
                Some(HitTarget::NoticeJump(id)) => self.jump_notice(id),
                Some(HitTarget::NoticeToggleRead(id)) => {
                    let focused = id == self.layout.focused;
                    self.ui.notices.toggle_read(id, focused);
                }
                Some(HitTarget::NoticeReadAll) => self.ui.notices.read_all(),
                Some(HitTarget::NoticeScopeToggle) => self.ui.notices.toggle_scope(),
                Some(HitTarget::NoticeViewToggle) => self.ui.notices.toggle_view(),
                Some(HitTarget::NoticeLane(i)) => {
                    self.ui.notices.select_lane(notices::Lane::from_index(i));
                }
                Some(HitTarget::NoticeToggleReadDrawer) => self.ui.notices.toggle_read_drawer(),
                Some(HitTarget::NoticeMute) => self.ui.notices.muted = !self.ui.notices.muted,
                Some(HitTarget::NoticeArea) => {}
                _ => self.ui.notices.open = false,
            }
            return;
        }
        if let Some(p) = &mut self.ui.git_picker {
            match hit {
                Some(HitTarget::GitRow(i)) if i < p.indices.len() => p.selected = i,
                Some(HitTarget::GitDiff | HitTarget::GitArea) => {}
                _ => self.ui.git_picker = None,
            }
            return;
        }
        if let Some(picker) = self.ui.picker.take() {
            if let Some(HitTarget::PickerRow(id)) = hit {
                if picker.contains(id) { self.choose_pane(id); }
            }
            return;
        }
        if self.ui.explorer.active && !matches!(&hit, Some(HitTarget::SidebarDirOpen(_)
            | HitTarget::SidebarFileSelect(_) | HitTarget::SidebarRefresh | HitTarget::SidebarArea)) {
            self.ui.explorer.close();
        }
        let Some(target) = hit else {
            self.ui.agent_menu_open = false;
            self.ui.help_overlay_open = false;
            self.ui.selection = None;
            return;
        };

        // A second click can arrive before the closed launcher is redrawn.
        if !self.ui.agent_menu_open && matches!(target,
            HitTarget::SpawnAgent(_)) {
            return;
        }
        if self.ui.agent_menu_open && !matches!(target, HitTarget::AgentMenuOverlay
            | HitTarget::SpawnAgent(_)) {
            self.ui.agent_menu_open = false;
            return;
        }
        if !matches!(target, HitTarget::HelpToggle | HitTarget::HelpOverlay) {
            self.ui.help_overlay_open = false;
        }
        if !matches!(target, HitTarget::PaneBody(_)) {
            self.ui.selection = None;
        }

        // Hit regions come from the last frame. A PTY can exit or the project
        // can switch before its queued mouse event is handled.
        if let HitTarget::PaneFloat(id) | HitTarget::FloatResize(id,_,_) | HitTarget::PaneHeader(id) | HitTarget::PaneBody(id) | HitTarget::PaneList(id)
            | HitTarget::TopPanePill(id) | HitTarget::StackTab(id) | HitTarget::PaneZoom(id)
            | HitTarget::PaneSplitRight(id) | HitTarget::PaneClose(id) = &target
        {
            if !self.layout.contains(*id) || !self.panes.contains_key(id) { return; }
        }

        match target {
            HitTarget::Run(a) => self.run_action(a),
            HitTarget::Hosts => self.choose_host(),
            HitTarget::Settings => self.open_settings(),
            HitTarget::Palette(_) | HitTarget::Setting(_) | HitTarget::MenuHelp => {}
            HitTarget::Projects => self.project_menu(),
            HitTarget::ProjectRow(_) | HitTarget::ProjectEdit(_) => {}
            HitTarget::NoticeToggle => {
                self.sync_notice_board();
                self.ui.notices.toggle();
            }
            HitTarget::NoticeJump(id) => self.jump_notice(id),
            HitTarget::NoticeArea
            | HitTarget::NoticeMute
            | HitTarget::NoticeToggleRead(_)
            | HitTarget::NoticeReadAll
            | HitTarget::NoticeScopeToggle
            | HitTarget::NoticeViewToggle
            | HitTarget::NoticeLane(_)
            | HitTarget::NoticeToggleReadDrawer => {}
            HitTarget::GitOpen => self.open_git(),
            HitTarget::GitRow(_) | HitTarget::GitArea | HitTarget::GitDiff | HitTarget::PickerRow(_) => {}
            HitTarget::PaneFloat(id)=>self.toggle_float(id),
            HitTarget::FloatResize(id,x,y)=>{
                self.choose_pane(id);
                self.begin_float(id,pos,(x,y));
            }
            HitTarget::PaneHeader(id) => {
                self.choose_pane(id);
                if self.layout.floating.active(id){
                    self.begin_float(id,pos,(0,0));
                }else{self.reorder = Reorder::begin(&self.layout, id, pos);}
                self.update_hover_cursor(pos);
            }
            HitTarget::PaneList(id) => {
                self.ui.ime_preedit = None;
                self.ui.picker = Some(crate::ui::picker::Picker::new(&self.layout, id));
            }
            HitTarget::TopPanePill(id) | HitTarget::StackTab(id) => {
                self.choose_pane(id);
            }
            HitTarget::PaneZoom(id) => {
                let op = if self.layout.zoomed == Some(id) {
                    UiOp::Unzoom
                } else {
                    UiOp::Zoom
                };
                let before = self.layout.clone();
                if self.layout.apply_ui(id, op, None, None, None, None).is_ok() {
                    self.layout.commit_layout(&before, "最大化切换");
                    self.activate_terminal();
                }
            }
            HitTarget::PaneSplitRight(id) => self.split_shell_at(id, Some(Dir::Right)),
            HitTarget::PaneClose(id) => {
                self.request_close_pane(id);
            }
            HitTarget::PaneBody(id) => {
                self.choose_pane(id);
                if let Some((row, col)) = self.hit_cell_at(id, pos) {
                    self.ui.selection = Some(PaneSelection {
                        pane: id,
                        start: (row, col),
                        end: (row, col),
                    });
                    self.selecting_pane = Some(id);
                } else {
                    self.ui.selection = None;
                }
            }
            HitTarget::ScrollToBottom(id) => {
                if let Some(rt) = self.panes.get_mut(&id) {
                    rt.vt.scroll_to_bottom();
                }
            }
            HitTarget::HelpToggle => {
                self.ui.help_overlay_open = !self.ui.help_overlay_open;
            }
            HitTarget::HelpOverlay
            | HitTarget::AgentMenuOverlay
            | HitTarget::FileConfirm(_) | HitTarget::SidebarArea => {}
            HitTarget::SidebarToggle => {
                self.ui.toggle_sidebar();
            }
            HitTarget::SidebarRefresh => {
                self.refresh_sidebar_if_needed(true);
                let is_agent = self
                    .registry
                    .get(self.layout.focused)
                    .map(|r| r.agent.is_agent())
                    .unwrap_or(false);
                if is_agent {
                    self.telemetry.trigger_refresh(true);
                    self.show_toast("正在刷新目录与当前 Agent 额度", 0x34D399);
                } else {
                    self.show_toast("正在刷新目录与磁盘空间", 0x6B95F6);
                }
            }
            HitTarget::SidebarDirOpen(path) | HitTarget::SidebarFileSelect(path) if self.mods.shift_key() => {
                if self.ui.shell_sidebar.entries.iter().any(|e|e.full_path==path) {
                    self.pick_sidebar_row(&path);
                    self.ui.explorer.toggle_mark(path);
                }
            }
            HitTarget::SidebarDirOpen(path) => {
                if self.sidebar_cwd()!=self.ui.shell_sidebar.cwd {return;}
                self.pick_sidebar_row(&path);
                if Path::new(&self.ui.shell_sidebar.cwd).parent()==Some(path.as_path()){
                    self.browse_directory(path);
                } else {
                    self.ui.explorer.toggle_branch(path);
                    self.refresh_sidebar_if_needed(true);
                }
            }
            HitTarget::SidebarFileSelect(path) => self.select_file(path, self.mods.control_key()),
            HitTarget::DockArea => {
                self.ui.focus_target = FocusTarget::CommandDock;
            }
            HitTarget::ModePill => {
                self.ui.focus_target = FocusTarget::CommandDock;
                self.ui.input_mode = self.ui.input_mode.cycle();
                self.refresh_live_route_hint();
            }
            HitTarget::AgentMenuBtn => self.toggle_launcher(),
            HitTarget::ShortcutLock => self.toggle_shortcut_lock(),
            HitTarget::LayoutHistory { redo } => self.navigate_layout(redo),
            HitTarget::SpawnAgent(ag) if self.ui.agent_choices.contains(&ag) => self.launch_selected(ag),
            HitTarget::SpawnAgent(_) => {}
            HitTarget::BannerConfirm => self.confirm_inline_banner(false),
            HitTarget::BannerSecondary => self.confirm_inline_banner(true),
            HitTarget::BannerCancel => self.cancel_dock_queue(),
            HitTarget::FixCandidate(idx) => {
                if let Some(InlineBanner::PendingFix { candidates, .. }) = &self.ui.inline_banner {
                    if let Some(c) = candidates.get(idx).cloned() {
                        self.ui.dock_text = c;
                        self.ui.dock_cursor_byte = self.ui.dock_text.len();
                        self.ui.inline_banner = None;
                        self.ui.focus_target = FocusTarget::CommandDock;
                        self.refresh_live_route_hint();
                    }
                }
            }
            HitTarget::Divider {
                path,
                axis,
                split_rect,
            } => {
                self.ui.dragging_divider = true;
                self.drag = Some(DragState {
                    before: self.layout.clone(),
                    path,
                    axis,
                    split_rect,
                });
            }
        }
    }
}
