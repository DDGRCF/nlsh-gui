use crate::ui::controller::*;

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub(in crate::ui::controller) struct LaunchHistory(VecDeque<String>);

impl LaunchHistory {
    pub(in crate::ui::controller) fn record(&mut self, agent: AgentKind) {
        if agent.is_agent() {
            self.0.push_front(agent.as_str().into());
            self.0.truncate(64);
        }
    }

    fn order(&self, choices: &mut [AgentKind]) {
        debug_assert_eq!(choices.first(), Some(&AgentKind::Shell));
        choices[1..].copy_from_slice(AgentKind::all_agents());
        let mut scores = HashMap::<&str, f64>::new();
        for (age, name) in self.0.iter().take(64).enumerate() {
            *scores.entry(name).or_default() += (-(age as f64) / 12.).exp2();
        }
        let score = |a: &AgentKind| scores.get(a.as_str()).copied().unwrap_or_default();
        choices[1..].sort_by(|a,b| score(b).total_cmp(&score(a)));
    }
}

#[test]
fn shell_is_fixed_and_agent_order_balances_frequency_and_recency() {
    let mut ui = UiState::default();
    let mut history = LaunchHistory::default();
    for a in [AgentKind::Pi, AgentKind::Pi, AgentKind::Codex, AgentKind::Shell] {
        history.record(a);
    }
    history.order(&mut ui.agent_choices);
    assert_eq!(&ui.agent_choices[..3], &[AgentKind::Shell,AgentKind::Pi,AgentKind::Codex]);
    history.record(AgentKind::Codex);
    assert_eq!(ui.agent_choices[1],AgentKind::Pi);
    history.order(&mut ui.agent_choices);
    assert_eq!(&ui.agent_choices[..3], &[AgentKind::Shell,AgentKind::Codex,AgentKind::Pi]);
    for _ in 0..80 { history.record(AgentKind::Claude); }
    assert_eq!(history.0.len(),64);
    history.order(&mut ui.agent_choices);
    assert_eq!(ui.agent_choices[0],AgentKind::Shell);
    assert_eq!(&ui.agent_choices[1..], AgentKind::all_agents());
}

impl CockpitApp {
    pub(in crate::ui::controller) fn toggle_shortcut_lock(&mut self) {
        let id = self.layout.focused;
        self.ui.focus_target = FocusTarget::PaneTerminal(id);
        self.ui.ime_preedit = None;
        self.ui.help_overlay_open = false;
        self.quit_armed = None;
        if self.ui.locked_panes.remove(&id) {
            self.show_toast("已恢复面板快捷键", 0x58A6FF);
        } else {
            self.ui.locked_panes.insert(id);
            self.show_toast("按键已直通当前终端 · Alt+M 解锁", 0xDB6D28);
        }
    }

    pub(in crate::ui::controller) fn toggle_launcher(&mut self) {
        self.ui.agent_menu_open = !self.ui.agent_menu_open;
        if self.ui.agent_menu_open {
            self.ui.agent_index = 0;
            self.launches.order(&mut self.ui.agent_choices);
        }
        self.ui.help_overlay_open = false;
        self.ui.ime_preedit = None;
        self.ui.agent_placement = AgentLaunchPlacement::Auto;
        self.quit_armed = None;
    }

    pub(in crate::ui::controller) fn launcher_step(&mut self, delta: isize) {
        self.ui.agent_index = (self.ui.agent_index as isize + delta)
            .rem_euclid(self.ui.agent_choices.len() as isize) as usize;
    }

    pub(in crate::ui::controller) fn launcher_key(&mut self, key: &Key, repeat: bool) {
        let ch = match key {
            Key::Character(c) => c.to_ascii_lowercase(),
            _ => String::new(),
        };
        match key {
            Key::Named(NamedKey::Escape) => self.ui.agent_menu_open = false,
            Key::Named(NamedKey::Enter) if !repeat => {
                self.launch_selected(self.ui.agent_choices[self.ui.agent_index])
            }
            Key::Named(NamedKey::ArrowUp) => self.launcher_step(-1),
            Key::Named(NamedKey::ArrowDown) => self.launcher_step(1),
            _ if ch == "j" => self.launcher_step(1),
            _ if ch == "k" => self.launcher_step(-1),
            _ if ch == "h"
                || ch == "l"
                || matches!(key, Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)) =>
            {
                let modes = AgentLaunchPlacement::MODES;
                let index = modes
                    .iter()
                    .position(|m| *m == self.ui.agent_placement)
                    .unwrap();
                let delta = if ch == "h" || matches!(key, Key::Named(NamedKey::ArrowLeft)) {
                    modes.len() - 1
                } else {
                    1
                };
                self.ui.agent_placement = modes[(index + delta) % modes.len()];
            }
            _ => {}
        }
    }

    pub(in crate::ui::controller) fn launch_selected(&mut self, agent: AgentKind) {
        self.ui.agent_menu_open = false;
        let id = self.layout.focused;
        let cwd = self
            .registry
            .get(id)
            .map(|r| PathBuf::from(&r.cwd))
            .unwrap_or_else(|| self.cwd.clone());
        let cmd = self.with_pi_binding(build_agent_launch_cmd(agent, None, None, ""));
        let placement = std::mem::replace(&mut self.ui.agent_placement, AgentLaunchPlacement::Auto);
        let result = match placement {
            AgentLaunchPlacement::Auto => self
                .spawn_pane_with(SpawnLayout::Split, None, None, None, agent, &cwd, &cmd)
                .map(|_| ()),
            AgentLaunchPlacement::Current if agent == AgentKind::Shell => {
                let idle = self.registry.get(id).is_some_and(|r| !r.is_busy_interactive()
                    && !r.command_running && !r.pid.is_some_and(nlsh_telemetry::proc_bind::foreground_command));
                if idle {
                    Ok(())
                } else {
                    self.spawn_pane_with(SpawnLayout::Stack, None, None, Some(id), agent, &cwd, &cmd)
                        .map(|_| ())
                }
            }
            AgentLaunchPlacement::Current => {
                self.spawn_in_current_pane(id, agent, &cwd, &cmd, "")
            }
            _ => {
                let (layout, dir) = match placement {
                    AgentLaunchPlacement::Stack => (SpawnLayout::Stack, None),
                    AgentLaunchPlacement::SplitDown => (SpawnLayout::Split, Some(Dir::Down)),
                    _ => (SpawnLayout::Split, Some(Dir::Right)),
                };
                self.spawn_pane_with(layout, dir, None, Some(id), agent, &cwd, &cmd)
                    .map(|_| ())
            }
        };
        match result {
            Ok(()) => self.activate_terminal(),
            Err(e) => self.show_toast(&format!("启动失败 {e}"), 0xF85149),
        }
    }

    pub(in crate::ui::controller) fn forward_terminal_key(&mut self, id: PaneId, event: &winit::event::KeyEvent) {
        if let Some(bytes) = encode_winit_key(event, self.mods) {
            if let Some(rt) = self.panes.get_mut(&id) {
                rt.vt.scroll_to_bottom();
                rt.pty.write_bytes(&bytes);
            }
        }
    }

    pub(in crate::ui::controller) fn handle_launcher_shortcuts(&mut self, event: &winit::event::KeyEvent) -> bool {
        let (alt, ctrl, shift) = (
            self.mods.alt_key(),
            self.mods.control_key(),
            self.mods.shift_key(),
        );
        let key = &event.logical_key;
        if self.ui.projects.selected.is_some()
            || self.ui.notices.open
            || self.ui.picker.is_some()
            || self.ui.git_picker.is_some()
            || self.ui.explorer.active
        {
            return false;
        }
        if !self.ui.agent_menu_open
            && self.mods == ModifiersState::ALT
            && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("m"))
        {
            if !event.repeat {
                self.toggle_shortcut_lock();
            }
            return true;
        }
        if !self.ui.agent_menu_open
            && !self.ui.help_overlay_open
            && matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_))
            && self.ui.locked_panes.contains(&self.layout.focused)
        {
            self.forward_terminal_key(self.layout.focused, event);
            return true;
        }
        if ((alt && !ctrl && !shift) || (ctrl && shift && !alt))
            && matches!(key,Key::Character(c) if c.eq_ignore_ascii_case("a"))
        {
            if !event.repeat {
                self.toggle_launcher();
            }
            return true;
        }
        if self.ui.agent_menu_open && alt && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("t")) {
            if !event.repeat { self.toggle_launcher(); }
            return true;
        }
        if self.ui.agent_menu_open {
            self.launcher_key(key, event.repeat);
            return true;
        }
        if alt && !ctrl && matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_))
            && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("u"))
        {
            if !event.repeat { self.navigate_layout(shift); }
            return true;
        }
        if alt && !ctrl && !shift && matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_)) {
            if let Key::Character(c) = key {
                match c.to_ascii_lowercase().as_str() {
                    "t" => {
                        if !event.repeat {
                            self.toggle_launcher();
                            self.ui.agent_placement = AgentLaunchPlacement::Stack;
                        }
                    }
                    "0" | "," | "." => {
                        if !event.repeat {
                            let before = self.layout.clone();
                            let label = if c == "0" {
                                self.layout.arrange(nlsh_layout::Preset::Spiral);
                                "递进分屏"
                            } else {
                                self.layout.cycle_layout(c == ",")
                            };
                            self.layout.commit_layout(&before, "切换布局");
                            self.show_toast(label, 0x58A6FF);
                        }
                    }
                    "[" | "]" => {
                        let id = self.layout.focused;
                        let snap = self.layout.unzoomed_snapshot();
                        let Some(sb) = snap.stack_bars.iter().find(|s| s.panes.contains(&id))
                        else {
                            return false;
                        };
                        let n = sb.panes.len();
                        let step = if c == "[" { n - 1 } else { 1 };
                        self.layout.cycle_stack_tab(id, (sb.active_idx + step) % n);
                        self.sync_terminal_focus();
                    }
                    _ => return false,
                }
                return true;
            }
        }
        false
    }
}
