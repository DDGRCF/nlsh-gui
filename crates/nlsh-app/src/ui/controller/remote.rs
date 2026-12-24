//! Remote input owns the whole surface. Never route a disconnected key to a local PTY.
use super::*;
use crate::remote::client::SessionClient;
use crate::render::{theme::*, DrawList};
use std::io::Read;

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
        std::thread::spawn(move || {
            let mut names = hosts();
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
        let (host, name) = dest.split_once('/').unwrap_or((&dest, "main"));
        match SessionClient::new(
            host.to_owned(),
            name.to_owned(),
            attach_only,
            self.wake_cb.clone(),
        ) {
            Ok(client) => {
                self.ui.ime_preedit = None;
                self.selecting_pane = None;
                self.hits.clear();
                self.remote = Some(client);
            }
            Err(e) => self.show_toast(&format!("连接失败 · {e}"), STATUS_AMBER),
        }
    }
    pub(super) fn remote_key(&mut self, event: &winit::event::KeyEvent) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        if self.mods == ModifiersState::ALT
            && matches!(&event.logical_key,Key::Character(c) if c=="o")
        {
            if !event.repeat {
                self.leave_remote();
            }
        } else if !r.ready {
            if !event.repeat && matches!(event.logical_key, Key::Named(NamedKey::Enter)) {
                r.retry();
            }
        } else if let Some(data) = encode_winit_key(event, self.mods) {
            r.vt.scroll_to_bottom();
            r.input(&data);
        }
    }
    pub(super) fn leave_remote(&mut self) {
        self.remote = None;
        self.ui.ime_preedit = None;
        self.ime_target = None;
        self.ui.focus_target = FocusTarget::PaneTerminal(self.layout.focused);
        self.show_toast("已返回本地", ACCENT_PRIMARY);
    }
    pub(super) fn draw_remote(&mut self) {
        let (Some(r), Some(window), Some(renderer)) =
            (&mut self.remote, &self.window, &mut self.renderer)
        else {
            return;
        };
        let atlas = &mut self.atlas;
        let (w, h) = (self.ui.width, self.ui.height);
        let cols = (((w - 32.) / atlas.mono_cell_w).floor() as u16).clamp(4, 500);
        let rows = (((h - TOP_BAR_H - 32.) / atlas.mono_line_h).floor() as u16).clamp(2, 200);
        r.resize(cols, rows);
        r.vt.refresh_grid(&mut r.grid);
        let mut draw = DrawList::default();
        let l = draw.add_layer(None);
        let color = if r.ready { ACCENT_SPAWN } else { STATUS_AMBER };
        let right = crate::ui::chrome::draw(l, atlas, &self.ui, w);
        l.push_rect(0., TOP_BAR_H - 1., w, 1., rgba_hex(color, 0.55));
        l.push_rounded_rect(8., 5., 92., 24., 6., rgba_hex(color, 0.11), 0., [0.; 4]);
        l.push_text(
            atlas,
            "返回本地 Alt+O",
            14.,
            9.,
            11.5,
            TEXT_PRIMARY,
            1.,
            false,
            false,
            None,
        );
        l.push_rounded_rect(113., 14., 6., 6., 3., rgba_hex(color, 1.), 0., [0.; 4]);
        let label = format!("{}   /   {}", r.host, r.name);
        l.push_text(
            atlas,
            &label,
            127.,
            9.,
            12.,
            color,
            1.,
            false,
            true,
            Some((right - 140.).max(5.)),
        );
        l.push_rounded_rect(
            8.,
            TOP_BAR_H + 8.,
            w - 16.,
            h - TOP_BAR_H - 16.,
            8.,
            rgba_hex(BG_L1, 1.),
            1.,
            rgba_hex(color, 0.36),
        );
        crate::ui::cockpit::terminal_cells(
            l,
            atlas,
            &r.grid,
            [16., TOP_BAR_H + 16.],
            (cols, rows),
            None,
            1.,
            if r.ready { 1. } else { 0.72 },
        );
        let x = 16. + r.grid.cursor_col as f32 * atlas.mono_cell_w;
        let y = TOP_BAR_H + 16. + r.grid.cursor_row as f32 * atlas.mono_line_h;
        if r.ready && r.grid.cursor_visible && r.grid.display_offset == 0 {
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
        if !r.ready {
            let status = format!("{}    Enter 重试    Alt+O 返回本地", r.status());
            let bw = (atlas.measure_text_width(&status, 12., false) + 28.).min(w - 28.);
            l.push_rounded_rect(
                w - bw - 14.,
                TOP_BAR_H + 14.,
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
                TOP_BAR_H + 24.,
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
        let data = tokio::task::spawn_blocking(move || crate::remote::upload(&code == b"NLSHGZIP")).await??;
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
