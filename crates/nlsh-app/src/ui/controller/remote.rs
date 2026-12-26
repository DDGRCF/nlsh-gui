//! Remote input owns the whole surface. Never route a disconnected key to a local PTY.
use super::*;
use crate::remote::client::SessionClient;
use crate::render::{theme::*, DrawList};
use std::io::Read;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Local,
    Projects,
    Connect,
    Disconnect,
    Switch(usize),
    Pane(u32),
    New,
    Close,
    Side(bool),
    Parent,
    Row(usize),
    Terminal,
}
fn hosts() -> Vec<String> {
    let Some(home) = std::env::var_os("HOME") else {
        return vec![];
    };
    let mut data = String::new();
    if let Ok(f) = std::fs::File::open(PathBuf::from(home).join(".ssh/config")) {
        let _ = f.take(512 * 1024).read_to_string(&mut data);
    }
    let mut names = Vec::new();
    for line in data.lines() {
        let mut words = line.split('#').next().unwrap_or("").split_whitespace();
        if words.next().is_some_and(|s| s.eq_ignore_ascii_case("host")) {
            names.extend(
                words
                    .filter(|s| crate::remote::valid_name(s))
                    .map(str::to_owned),
            );
        }
    }
    names.sort();
    names.dedup();
    names
}
impl CockpitApp {
    pub(super) fn choose_host(&mut self) {
        if self.ui.inferring || !self.dock_queue.is_empty() || self.ui.inline_banner.is_some() {
            self.show_toast("请先完成当前面板操作", STATUS_AMBER);
            return;
        }
        let mut p = crate::ui::palette::Palette::new(None);
        p.hosts(Vec::new());
        let id = p.id;
        self.ui.palette = Some(p);
        self.ui.ime_preedit = None;
        let tx = self.async_tx.clone();
        let wake = self.wake_cb.clone();
        let history = self.ssh_history.clone();
        let saved: Vec<_> = self.projects.remote.keys().cloned().collect();
        std::thread::spawn(move || {
            let mut names = hosts();
            names.extend(saved);
            history.order_hosts(&mut names);
            let _ = tx.send(AsyncResult::Hosts(id, names));
            wake();
        });
    }
    pub(super) fn list_remote_sessions(&mut self, host: String) {
        let Some(rt) = &self.rt else { return };
        let tx = self.async_tx.clone();
        let wake = self.wake_cb.clone();
        let p = self.ui.palette.as_mut().unwrap();
        p.begin_sessions(host.clone());
        let id = p.id;
        rt.spawn(async move {
            let result = tokio::time::timeout(crate::remote::TIMEOUT, list(&host))
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("查询超时")));
            let _ = tx.send(AsyncResult::Sessions(id, result));
            wake();
        });
    }
    pub(super) fn connect_host(&mut self, dest: String, attach_only: bool) {
        self.resume_after_menu = None;
        let (host, name) = dest.split_once('/').unwrap_or((&dest, "main"));
        if let Some(index) = self
            .parked
            .iter()
            .position(|r| r.host == host && r.name == name)
        {
            if self.parked[index].can_resume() {
                self.switch_remote(index);
                return;
            }
            self.parked.remove(index);
        }
        match SessionClient::new(
            host.to_owned(),
            name.to_owned(),
            attach_only,
            self.wake_cb.clone(),
        ) {
            Ok(client) => {
                self.park_current();
                self.selecting_pane = None;
                self.hits.clear();
                self.grids.clear();
                self.remote = Some(client);
            }
            Err(e) => self.show_toast(&format!("连接失败 · {e}"), STATUS_AMBER),
        }
    }
    pub(super) fn resume_remote_after_menu(&mut self) {
        if self.ui.projects.selected.is_some()
            || self.ui.projects.editor.is_some()
            || self.ui.palette.is_some()
        {
            return;
        }
        if let Some(dest) = self.resume_after_menu.take() {
            if let Some(i) = self.parked.iter().position(|r| r.destination() == dest) {
                self.switch_remote(i);
            }
        }
    }
    fn park_current(&mut self) {
        self.ui.ime_preedit = None;
        self.ime_target = None;
        self.remote_hits.clear();
        if let Some(mut r) = self.remote.take() {
            if r.can_resume() {
                r.park(true);
                self.parked.push(r);
            }
        }
    }
    fn switch_remote(&mut self, index: usize) {
        if index >= self.parked.len() {
            return;
        }
        // Keep the same circular ordering for both directions of Alt+[ / Alt+].
        self.park_current();
        self.parked.rotate_left(index);
        let mut r = self.parked.remove(0);
        self.hits.clear();
        self.grids.clear();
        self.selecting_pane = None;
        r.park(false);
        self.remote = Some(r);
    }
    fn remote_action(&mut self, action: Action) {
        use self::Action::*;
        if matches!(action, Local | Projects | Connect | Disconnect) {
            let dest = self.remote.as_ref().map(|r| r.destination());
            if matches!(action, Projects | Connect) {
                self.resume_after_menu = dest.clone();
            }
            if matches!(action, Disconnect) {
                self.remote = None;
            }
            self.park_current();
            self.ui.focus_target = FocusTarget::PaneTerminal(self.layout.focused);
            match action {
                Projects => {
                    self.project_menu();
                    if let Some(i) = self
                        .ui
                        .projects
                        .destinations
                        .iter()
                        .find_map(|(&i, d)| (Some(d) == dest.as_ref()).then_some(i))
                    {
                        self.ui.projects.selected = Some(i);
                    }
                }
                Connect => self.choose_host(),
                _ => {}
            }
            return;
        }
        if let Switch(i) = action {
            self.switch_remote(i);
            return;
        }
        let Some(r) = self.remote.as_mut().filter(|r| r.ready) else {
            return;
        };
        self.ui.ime_preedit = None;
        self.ime_target = None;
        match action {
            Pane(id) if id != r.focus => r.action(b'F', id),
            New if r.panels.len() < crate::remote::MAX_PANES => r.action(b'N', r.focus),
            Close => r.closing = Some(r.focus),
            Side(git) => r.toggle_side(git),
            Row(index) => {
                r.selected = index;
                if r.side
                    .as_ref()
                    .is_some_and(|s| s.rows.get(index).is_some_and(|v| v.1))
                {
                    r.browse(true);
                }
            }
            Parent => r.browse(false),
            Terminal => r.side = None,
            _ => {}
        }
    }
    pub(super) fn remote_click(&mut self, pos: (f32, f32)) {
        if self.remote.as_ref().is_some_and(|r| r.closing.is_some()) {
            return;
        }
        if let Some((_, a)) = self
            .remote_hits
            .iter()
            .find(|(rect, _)| crate::ui::cockpit::point_in_rect(Some(pos), *rect))
        {
            self.remote_action(*a);
        }
    }
    pub(super) fn remote_key(&mut self, event: &winit::event::KeyEvent) {
        use self::Action::*;
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        let key = &event.logical_key;
        if let Some(target) = r.closing {
            match key {
                Key::Named(NamedKey::Enter) if !event.repeat && target == r.focus => {
                    r.action(b'X', target)
                }
                Key::Named(NamedKey::Escape) => r.closing = None,
                _ => {}
            }
            return;
        }
        let letter = match key {
            Key::Character(s) => s.to_ascii_lowercase(),
            _ => String::new(),
        };
        let action = if self.mods == ModifiersState::ALT {
            match letter.as_str() {
                "w" => Some(Projects),
                "o" => Some(Local),
                "n" => Some(New),
                "b" => Some(Side(false)),
                "g" => Some(Side(true)),
                "]" => Some(Switch(0)),
                "[" => Some(Switch(self.parked.len().saturating_sub(1))),
                s if matches!(s.as_bytes(), [b'1'..=b'9']) => {
                    let Some(p) = r.panels.get((s.as_bytes()[0] - b'1') as usize) else {
                        return;
                    };
                    Some(Pane(p.id))
                }
                _ => None,
            }
        } else if self.mods == ModifiersState::CONTROL | ModifiersState::SHIFT {
            match letter.as_str() {
                "w" => Some(Close),
                "o" => Some(Disconnect),
                _ => None,
            }
        } else if self.mods == ModifiersState::CONTROL | ModifiersState::ALT && letter == "o" {
            Some(Connect)
        } else {
            None
        };
        if let Some(a) = action {
            if !event.repeat {
                self.remote_action(a);
            }
            return;
        }
        if !r.ready {
            if !event.repeat && matches!(key, Key::Named(NamedKey::Enter)) {
                r.retry();
            }
            return;
        }
        if let Some(side) = &r.side {
            match key {
                Key::Named(NamedKey::Escape) => r.side = None,
                Key::Named(NamedKey::ArrowDown) => {
                    r.selected = (r.selected + 1).min(side.rows.len().saturating_sub(1))
                }
                Key::Named(NamedKey::ArrowUp) => r.selected = r.selected.saturating_sub(1),
                Key::Named(NamedKey::Enter | NamedKey::ArrowRight) if !event.repeat => {
                    r.browse(true)
                }
                Key::Named(NamedKey::ArrowLeft | NamedKey::Backspace) => r.browse(false),
                Key::Named(NamedKey::F5) => r.refresh_side(),
                _ => {}
            }
        } else if let Some(data) = encode_winit_key(event, self.mods) {
            r.vt.scroll_to_bottom();
            r.input(&data);
        }
    }
    pub(super) fn draw_remote(&mut self) {
        let (Some(r), Some(window), Some(renderer)) =
            (&mut self.remote, &self.window, &mut self.renderer)
        else {
            return;
        };
        let atlas = &mut self.atlas;
        let (w, h) = (self.ui.width, self.ui.height);
        let top = TOP_BAR_H + 34.;
        let panel_w = if r.side.is_some() {
            (w * 0.33).clamp(158., 380.)
        } else {
            0.
        };
        let cols = (((w - panel_w - 32.) / atlas.mono_cell_w).floor() as u16).clamp(4, 500);
        let rows = (((h - top - 32.) / atlas.mono_line_h).floor() as u16).clamp(2, 200);
        r.resize(cols, rows);
        r.vt.refresh_grid(&mut r.grid);
        let mut draw = DrawList::default();
        let l = draw.add_layer(None);
        let color = if r.ready { ACCENT_SPAWN } else { STATUS_AMBER };
        let right = crate::ui::chrome::draw(l, atlas, &self.ui, w);
        let hits = &mut self.remote_hits;
        hits.clear();
        let mut button =
            |x: f32, y: f32, width: f32, label: &str, action: Action, selected: bool| {
                let rect = [x, y, width, 25.];
                let hover = crate::ui::cockpit::point_in_rect(self.ui.hover_pos, rect);
                let bg = if selected { color } else { BG_HOVER };
                l.push_rounded_rect(
                    x,
                    y,
                    width,
                    25.,
                    6.,
                    rgba_hex(
                        bg,
                        if selected {
                            0.14
                        } else if hover {
                            0.85
                        } else {
                            0.28
                        },
                    ),
                    0.,
                    [0.; 4],
                );
                l.push_text(
                    atlas,
                    label,
                    x + 6.,
                    y + 5.,
                    11.5,
                    if selected { color } else { TEXT_PRIMARY },
                    1.,
                    false,
                    selected,
                    Some((width - 11.).max(4.)),
                );
                hits.push((rect, action));
            };
        use self::Action::*;
        let compact = w < 650.;
        let unit = if compact { 39. } else { 77. };
        button(
            7.,
            5.,
            unit,
            if compact { "本地" } else { "本地 Alt+O" },
            Local,
            false,
        );
        button(
            10. + unit,
            5.,
            unit,
            if compact { "工程" } else { "工程 Alt+W" },
            Projects,
            false,
        );
        button(13. + 2. * unit, 5., 43., "＋SSH", Connect, false);
        let x = 60. + unit * 2.;
        let room = (right - x - 4.).max(42.);
        let count = (self.parked.len() + 1).min((room / 125.).floor().max(1.) as usize);
        let width = (room / count as f32).min(232.);
        let label = |client: &SessionClient| {
            let dest = client.destination();
            let name = self
                .projects
                .remote
                .get(&dest)
                .filter(|n| !n.is_empty())
                .unwrap_or(&dest);
            format!("{} {name}", if client.ready { "●" } else { "○" })
        };
        button(x, 5., width - 3., &label(r), Terminal, true);
        for (i, c) in self.parked.iter().take(count - 1).enumerate() {
            button(
                x + width * (i + 1) as f32,
                5.,
                width - 3.,
                &label(c),
                Switch(i),
                false,
            );
        }
        let y = TOP_BAR_H + 4.;
        button(
            7.,
            y,
            unit,
            if compact { "文件" } else { "文件 Alt+B" },
            Side(false),
            r.side.as_ref().is_some_and(|s| !s.query.git),
        );
        button(
            10. + unit,
            y,
            unit,
            if compact { "Git" } else { "Git Alt+G" },
            Side(true),
            r.side.as_ref().is_some_and(|s| s.query.git),
        );
        let x = 14. + unit * 2.;
        let room = (w - x - 72.).max(60.);
        let count = r.panels.len().min((room / 100.).floor().max(1.) as usize);
        let width = (room / count.max(1) as f32).min(176.);
        let current = r
            .panels
            .iter()
            .position(|p| p.id == r.focus)
            .unwrap_or_default();
        let start = current
            .saturating_sub(count / 2)
            .min(r.panels.len() - count);
        for (i, p) in r.panels.iter().enumerate().skip(start).take(count) {
            button(
                x + (i - start) as f32 * width,
                y,
                width - 3.,
                &format!("{}  {} · {}", i + 1, p.agent, p.state),
                Pane(p.id),
                p.id == r.focus,
            );
        }
        let x = x + count as f32 * width;
        if r.panels.len() < crate::remote::MAX_PANES {
            button(x, y, 29., " ＋", New, false);
        }
        button(x + 32., y, 29., " ×", Close, false);
        if let Some(side) = &r.side {
            let x = 8.;
            let title = if side.query.git {
                format!("Git · {}", side.root)
            } else {
                format!("↑  {}/{}", side.root, side.query.path)
            };
            button(x, top + 8., panel_w - 8., &title, Parent, true);
            let visible = ((h - top - 80.) / 24.).max(1.) as usize;
            let start = r
                .selected
                .saturating_sub(visible / 2)
                .min(side.rows.len().saturating_sub(visible));
            for (i, (name, dir)) in side.rows.iter().enumerate().skip(start).take(visible) {
                let label = format!(
                    "{}{}",
                    if *dir { "▸ " } else { "" },
                    name.replace(char::is_control, " ")
                );
                button(
                    x,
                    top + 39. + (i - start) as f32 * 24.,
                    panel_w - 8.,
                    &label,
                    Row(i),
                    r.selected == i,
                );
            }
            let hint = if side.error.is_empty() {
                "F5 刷新 · Esc 返回终端"
            } else {
                &side.error
            };
            l.push_text(
                atlas,
                hint,
                x + 5.,
                h - 28.,
                11.,
                TEXT_SECONDARY,
                1.,
                false,
                false,
                Some(panel_w - 12.),
            );
        }
        hits.push((
            [panel_w + 8., top + 8., w - panel_w - 16., h - top - 16.],
            Terminal,
        ));
        l.push_rounded_rect(
            panel_w + 8.,
            top + 8.,
            w - panel_w - 16.,
            h - top - 16.,
            8.,
            rgba_hex(BG_L1, 1.),
            1.,
            rgba_hex(color, 0.36),
        );
        crate::ui::cockpit::terminal_cells(
            l,
            atlas,
            &r.grid,
            [panel_w + 16., top + 16.],
            (cols, rows),
            None,
            1.,
            if r.ready { 1. } else { 0.72 },
        );
        let x = panel_w + 16. + r.grid.cursor_col as f32 * atlas.mono_cell_w;
        let y = top + 16. + r.grid.cursor_row as f32 * atlas.mono_line_h;
        if r.interactive() && r.grid.cursor_visible && r.grid.display_offset == 0 {
            let [cx, cy, width, height] =
                r.grid
                    .cursor_rect(x, y, atlas.mono_cell_w, atlas.mono_line_h);
            l.push_rect(cx, cy, width, height, rgba_hex(color, 1.));
            if let Some((text, _)) = &self.ui.ime_preedit {
                l.push_text(
                    atlas,
                    text,
                    x,
                    y,
                    atlas.mono_font_size,
                    TEXT_PRIMARY,
                    1.,
                    true,
                    false,
                    Some((w - x).max(10.)),
                );
            }
            window.set_ime_cursor_area(
                LogicalPosition::new(x, y),
                LogicalSize::new(2., atlas.mono_line_h),
            );
        }
        if !r.ready || r.closing.is_some() {
            let status = if r.closing.is_some() {
                if r.panels.len() == 1 {
                    "关闭最后一个面板并结束远端会话？ Enter / Esc".to_owned()
                } else {
                    "关闭远程面板？ Enter 确认 · Esc 取消".to_owned()
                }
            } else {
                format!("{}    Enter 重试    Alt+O 返回本地", r.status())
            };
            let bw = (atlas.measure_text_width(&status, 12., false) + 28.).min(w - 28.);
            l.push_rounded_rect(
                w - bw - 14.,
                top + 14.,
                bw,
                36.,
                8.,
                rgba_hex(BG_L2, 1.),
                1.,
                rgba_hex(color, 0.45),
            );
            l.push_text(
                atlas,
                &status,
                w - bw,
                top + 24.,
                12.,
                color,
                1.,
                false,
                false,
                Some(bw - 24.),
            );
        }
        let bg = rgba_hex(BG_L0, 1.);
        if let Err(e) = renderer.render(atlas, &draw, [bg[0] as f64, bg[1] as f64, bg[2] as f64]) {
            tracing::warn!("远程终端绘制失败 {e}");
        }
    }
}

async fn list(host: &str) -> Result<Vec<String>> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let cmd = crate::remote::ssh(host, "main", "list")?;
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    let mut code = [0; 8];
    stdout
        .read_exact(&mut code)
        .await
        .map_err(|_| anyhow::anyhow!("检查 SSH 登录和远端目录权限"))?;
    if matches!(&code, b"NLSHGET1" | b"NLSHGZIP") {
        let data = tokio::task::spawn_blocking(move || crate::remote::upload(&code == b"NLSHGZIP"))
            .await??;
        child.stdin.take().unwrap().write_all(&data).await?;
        stdout
            .read_exact(&mut code)
            .await
            .map_err(|_| anyhow::anyhow!("上传远程宿主失败"))?;
    }
    anyhow::ensure!(&code == b"NLSHOK01", crate::remote::handshake_error(&code));
    let mut data = Vec::new();
    stdout.take(65537).read_to_end(&mut data).await?;
    anyhow::ensure!(data.len() <= 65536, "会话列表过大");
    anyhow::ensure!(child.wait().await?.success(), "读取远程会话失败");
    let mut names: Vec<_> = std::str::from_utf8(&data)?
        .lines()
        .filter(|n| crate::remote::valid_name(n))
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}
