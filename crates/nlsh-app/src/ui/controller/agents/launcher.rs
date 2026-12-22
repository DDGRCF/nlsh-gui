use crate::ui::controller::*;

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub(in crate::ui::controller) struct LaunchHistory(VecDeque<String>);

impl LaunchHistory {
    pub(in crate::ui::controller) fn record(&mut self, agent: AgentKind) {
        if agent.is_agent() {
            self.remember(agent.as_str());
        }
    }

    pub(in crate::ui::controller) fn remember(&mut self, name: &str) {
        self.0.push_front(name.into());
        self.0.truncate(64);
    }

    fn scores(&self) -> HashMap<&str, f64> {
        let mut scores = HashMap::<&str, f64>::new();
        for (age, name) in self.0.iter().take(64).enumerate() {
            *scores.entry(name).or_default() += (-(age as f64) / 12.).exp2();
        }
        scores
    }

    pub(in crate::ui::controller) fn order_hosts(&self, names: &mut [String]) {
        let scores = self.scores();
        let score = |s: &String| scores.get(s.as_str()).copied().unwrap_or_default();
        names.sort_by(|a,b| score(b).total_cmp(&score(a)));
    }

    fn order(&self, choices: &mut Vec<AgentKind>) {
        choices.clear();
        choices.push(AgentKind::Shell);
        choices.extend_from_slice(AgentKind::all_agents());
        let scores = self.scores();
        let score = |a: &AgentKind| scores.get(a.as_str()).copied().unwrap_or_default();
        choices[1..].sort_by(|a,b| score(b).total_cmp(&score(a)));
    }
}

#[test]
fn ssh_order_keeps_config_aliases_and_balances_frequency_with_recency() {
    let mut history = LaunchHistory::default();
    for name in ["stale","work","work","dev"] { history.remember(name); }
    let mut names = ["a","b","dev","work"].map(String::from);
    history.order_hosts(&mut names);
    assert_eq!(names, ["work","dev","a","b"]);
    history.remember("dev");
    history.order_hosts(&mut names);
    assert_eq!(names, ["dev","work","a","b"]);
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

fn filter_agents(choices: &mut Vec<AgentKind>, query: &str) {
    let q = query.trim().to_lowercase();
    if q.is_empty() { return; }
    let rank = |a: &AgentKind| {
        let name = match a {
            AgentKind::Claude => "claude code",
            AgentKind::Pi if q == "派" => "派",
            AgentKind::Shell if q == "终端" => "终端",
            _ => crate::ui::cockpit::friendly_agent_name(*a),
        }.to_lowercase();
        let id = a.as_str();
        if id == q || name == q { 0 }
        else if id.starts_with(&q) || name.starts_with(&q) { 1 }
        else if id.contains(&q) || name.contains(&q) { 2 }
        else { 3 }
    };
    choices.retain(|a| rank(a) < 3);
    choices.sort_by_key(rank);
}

#[test]
fn launcher_matches_names_without_falling_back_to_shell() {
    for (q, expected) in [("Sh",AgentKind::Shell),("ClAuDe C",AgentKind::Claude),
        ("co",AgentKind::Codex),("派",AgentKind::Pi),("pi",AgentKind::Pi)] {
        let mut choices = UiState::default().agent_choices;
        filter_agents(&mut choices, q);
        assert_eq!(choices.first(), Some(&expected));
        filter_agents(&mut choices, "unknown");
        assert!(choices.is_empty());
    }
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
            self.ui.agent_query.clear();
            self.ui.agent_index = 0;
            self.launches.order(&mut self.ui.agent_choices);
        }
        self.ui.help_overlay_open = false;
        self.ui.ime_preedit = None;
        self.ui.agent_placement = if self.layout.floating.active(self.layout.focused) {
            AgentLaunchPlacement::Floating
        } else if self.layout.unzoomed_snapshot().stack_bars.iter().any(|s| s.panes.contains(&self.layout.focused)) {
            AgentLaunchPlacement::Stack
        } else {
            AgentLaunchPlacement::Auto
        };
        self.quit_armed = None;
    }

    pub(in crate::ui::controller) fn launcher_step(&mut self, delta: isize) {
        if self.ui.agent_choices.is_empty() { return; }
        self.ui.agent_index = (self.ui.agent_index as isize + delta)
            .rem_euclid(self.ui.agent_choices.len() as isize) as usize;
    }

    pub(in crate::ui::controller) fn launcher_input(&mut self, text: &str) {
        let q = &mut self.ui.agent_query;
        let remaining = 48usize.saturating_sub(q.chars().count());
        q.extend(text.chars().filter(|c| !c.is_control()).take(remaining));
        self.launches.order(&mut self.ui.agent_choices);
        filter_agents(&mut self.ui.agent_choices, q);
        self.ui.agent_index = 0;
    }

    pub(in crate::ui::controller) fn launcher_key(&mut self, key: &Key, repeat: bool) {
        let ctrl = self.mods.control_key();
        match key {
            Key::Named(NamedKey::Escape) => self.ui.agent_menu_open = false,
            Key::Named(NamedKey::Enter) if !repeat => {
                if let Some(&agent) = self.ui.agent_choices.get(self.ui.agent_index) {
                    if ctrl { self.ui.agent_placement = AgentLaunchPlacement::Floating; }
                    self.launch_selected(agent);
                }
            }
            Key::Named(NamedKey::ArrowUp) => self.launcher_step(-1),
            Key::Named(NamedKey::ArrowDown) => self.launcher_step(1),
            Key::Named(NamedKey::Backspace) => {
                self.ui.agent_query.pop();
                self.launcher_input("");
            }
            Key::Character(c) if ctrl && c == "n" => self.launcher_step(1),
            Key::Character(c) if ctrl && c == "p" => self.launcher_step(-1),
            Key::Character(c) if !ctrl => self.launcher_input(c),
            Key::Named(NamedKey::Space) => self.launcher_input(" "),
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
        let placement = std::mem::take(&mut self.ui.agent_placement);
        let result = self.spawn_placed(agent, &cwd, &cmd, |tree| match placement {
            AgentLaunchPlacement::Auto => tree.apply_spawn(SpawnLayout::Split, None, None, None),
            AgentLaunchPlacement::Stack => {
                if tree.floating.active(id) {
                    tree.set_floating(id, false, None);
                }
                tree.apply_spawn(SpawnLayout::Stack, None, None, Some(id))
            }
            AgentLaunchPlacement::Floating => tree.spawn_floating(),
        });
        match result {
            Ok(_) => self.activate_terminal(),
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
                    "f" => if !event.repeat {self.toggle_float(self.layout.focused);},
                    "v" => if !event.repeat {
                        let before=self.layout.clone();
                        if self.layout.toggle_float_layer(){
                            self.layout.commit_layout(&before,"切换悬浮层");
                            self.activate_terminal();
                        }else{self.show_toast("需要至少一个平铺面板和一个悬浮面板",0x8B949E);}
                    },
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
