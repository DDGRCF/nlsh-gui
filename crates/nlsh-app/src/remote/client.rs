use super::*;
use std::{
    process::Stdio,
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub struct SessionClient {
    pub host: String,
    pub name: String,
    attach_only: bool,
    instance: Option<Uuid>,
    link: Option<Link>,
    attempts: u8,
    retry: Option<Instant>,
    status: &'static str,
    pub vt: crate::terminal::AlacrittyVtBackend,
    pub grid: crate::terminal::RenderGrid,
    pub ready: bool,
    pub panels: Vec<Panel>,
    pub focus: u32,
    pub parked: bool,
    pub closing: Option<u32>,
    pub side: Option<Listing>,
    pub selected: usize,
    serial: u64,
    refresh: Instant,
    pending: Option<Instant>,
    wake: Arc<dyn Fn() + Send + Sync>,
}
pub enum Update {
    Uploading,
    Failed(&'static str),
    Snapshot(Uuid, u32, u16, u16, Vec<u8>),
    Bytes(u32, Vec<u8>),
    Panels(Vec<Panel>),
    Listing(u32, Listing),
    End,
}
struct Link {
    send: mpsc::SyncSender<Vec<u8>>,
    recv: mpsc::Receiver<Update>,
    child: Option<std::process::Child>,
    start: Instant,
}
impl Drop for Link {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}

fn stream(
    mut reader: impl Read,
    send: mpsc::SyncSender<Update>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Result<()> {
    let mut header = [0; 24];
    reader.read_exact(&mut header)?;
    ensure!(&header[..8] == WORKSPACE, "不兼容的远程协议");
    let id = Uuid::from_slice(&header[8..])?;
    loop {
        let (op, pane, data) = read_frame(&mut reader, 8 * 1024 * 1024)?;
        let event = match op {
            b'S' if data.len() >= 4 => {
                let cols = u16::from_be_bytes([data[0], data[1]]);
                let rows = u16::from_be_bytes([data[2], data[3]]);
                ensure!(
                    (4..=500).contains(&cols) && (2..=200).contains(&rows),
                    "无效快照"
                );
                Update::Snapshot(id, pane, cols, rows, data[4..].to_vec())
            }
            b'M' if data.len() <= 8192 => {
                let panels: Vec<Panel> = serde_json::from_slice(&data)?;
                ensure!(
                    panels.len() <= MAX_PANES && panels.iter().any(|p| p.id == pane),
                    "面板列表无效"
                );
                Update::Panels(panels)
            }
            b'D' if data.len() <= 1024 * 1024 => {
                Update::Listing(pane, serde_json::from_slice(&data)?)
            }
            b'B' if data.len() <= 65536 => Update::Bytes(pane, data),
            b'E' => Update::End,
            _ => anyhow::bail!("无效远程消息"),
        };
        if send.send(event).is_err() {
            return Ok(());
        }
        wake();
    }
}
impl SessionClient {
    pub fn new(
        host: String,
        name: String,
        attach_only: bool,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self> {
        let mut s = Self {
            host,
            name,
            attach_only,
            instance: None,
            link: None,
            attempts: 0,
            retry: None,
            status: "连接中",
            vt: crate::terminal::AlacrittyVtBackend::new(100, 30),
            grid: Default::default(),
            ready: false,
            panels: vec![],
            focus: 0,
            parked: false,
            closing: None,
            side: None,
            selected: 0,
            serial: 0,
            refresh: Instant::now(),
            pending: None,
            wake,
        };
        s.connect()?;
        Ok(s)
    }
    fn connect(&mut self) -> Result<()> {
        self.retry = None;
        self.ready = false;
        let mut child = ssh(
            &self.host,
            &self.name,
            if self.attach_only || self.instance.is_some() {
                "resume"
            } else {
                "workspace"
            },
        )?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
        let mut stdout = child.stdout.take().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let (bytes, recv) = mpsc::sync_channel(32);
        let (send, input) = mpsc::sync_channel::<Vec<u8>>(64);
        let wake = self.wake.clone();
        thread::spawn(move || {
            let mut prepare = || {
                let mut code = [0; 8];
                stdout
                    .read_exact(&mut code)
                    .map_err(|_| "SSH 失败 · 检查登录和远端目录权限")?;
                if matches!(&code, b"NLSHGET1" | b"NLSHGZIP") {
                    bytes.send(Update::Uploading).map_err(|_| "已取消")?;
                    wake();
                    let data = upload(&code == b"NLSHGZIP")
                        .map_err(|_| "本地缺少 nlsh-host，请重新构建或安装")?;
                    stdin
                        .write_all(&data)
                        .and_then(|_| stdout.read_exact(&mut code))
                        .map_err(|_| "上传失败 · 检查网络、空间和权限")?;
                }
                if &code != b"NLSHOK01" {
                    return Err(handshake_error(&code));
                }
                Ok(())
            };
            if let Err(reason) = prepare() {
                let _ = bytes.send(Update::Failed(reason));
            } else {
                thread::spawn(move || {
                    for data in input {
                        if stdin.write_all(&data).is_err() {
                            break;
                        }
                    }
                });
                let _ = stream(stdout, bytes, wake.clone());
            }
            wake();
        });
        self.link = Some(Link {
            send,
            recv,
            child: Some(child),
            start: Instant::now(),
        });
        self.status = if self.instance.is_some() {
            "正在重连"
        } else {
            "SSH 连接中"
        };
        Ok(())
    }
    pub fn can_resume(&self) -> bool {
        self.link.is_some() || self.retry.is_some()
    }
    pub fn has_session(&self) -> bool {
        self.instance.is_some()
    }
    pub fn status(&self) -> &str {
        self.status
    }
    pub fn retry(&mut self) {
        if self.link.is_none() {
            self.attempts = 0;
            if self.connect().is_err() {
                self.status = "无法启动 SSH"
            }
        }
    }
    fn disconnected(&mut self) {
        self.pending = None;
        self.closing = None;
        self.ready = false;
        self.link = None;
        if self.instance.is_some() && self.attempts < 3 {
            self.retry = Some(Instant::now() + Duration::from_secs(1 << self.attempts));
            self.attempts += 1;
            self.status = "连接中断 · 等待重连";
        } else {
            self.status = if self.instance.is_some() {
                "会话已断开"
            } else {
                "无法接入 · 检查会话是否存在或已被占用"
            };
        }
    }
    pub fn tick(&mut self) -> bool {
        use crate::terminal::VtBackend;
        if self.retry.is_some_and(|d| Instant::now() >= d) {
            if self.connect().is_err() {
                self.disconnected();
            }
            return true;
        }
        if self
            .pending
            .is_some_and(|t| t.elapsed() > Duration::from_secs(15))
        {
            self.disconnected();
            return true;
        }
        if self.ready
            && !self.parked
            && self.side.is_some()
            && self.refresh.elapsed() >= Duration::from_secs(5)
        {
            self.refresh_side();
        }
        let mut dirty = false;
        for _ in 0..32 {
            let Some(link) = &self.link else { break };
            if !self.ready && self.pending.is_none() && link.start.elapsed() > TIMEOUT {
                self.disconnected();
                return true;
            }
            match link.recv.try_recv() {
                Ok(Update::Uploading) => self.status = "首次连接 · 正在上传远程宿主",
                Ok(Update::Failed(reason)) => {
                    self.disconnected();
                    if self.retry.is_none() {
                        self.status = reason;
                    }
                    return true;
                }
                Ok(Update::Snapshot(id, pane, c, r, bytes)) => {
                    if self.instance.is_some_and(|old| old != id) {
                        self.status = "会话已更换 · 请重新选择主机";
                        self.link = None;
                        return true;
                    }
                    self.pending = None;
                    self.closing = None;
                    if pane != self.focus {
                        self.side = None;
                        self.focus = pane;
                    }
                    if self.parked {
                        self.send(frame(b'P', pane, &[]));
                        if self.link.is_none() {
                            return true;
                        }
                    } else {
                        self.vt = crate::terminal::AlacrittyVtBackend::new(c, r);
                        self.vt.feed(&bytes);
                    }
                    self.instance = Some(id);
                    self.ready = true;
                    self.attempts = 0;
                    self.status = "已连接";
                }
                Ok(Update::Bytes(pane, bytes)) => {
                    if pane == self.focus && self.ready && !self.parked {
                        self.vt.feed(&bytes)
                    }
                }
                Ok(Update::Panels(panels)) => self.panels = panels,
                Ok(Update::Listing(pane, list)) => {
                    if !self.parked
                        && pane == self.focus
                        && self.side.as_ref().is_some_and(|s| s.query == list.query)
                    {
                        self.selected = self.selected.min(list.rows.len().saturating_sub(1));
                        self.side = Some(list);
                    }
                }
                Ok(Update::End) => {
                    self.ready = false;
                    self.link = None;
                    self.pending = None;
                    self.closing = None;
                    self.status = "工程已结束 · 请重新打开";
                    return true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.disconnected();
                    return true;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
            dirty = true;
        }
        dirty
    }
    pub fn destination(&self) -> String {
        format!("{}/{}", self.host, self.name)
    }
    pub fn interactive(&self) -> bool {
        self.ready && !self.parked && self.closing.is_none() && self.side.is_none()
    }
    pub fn park(&mut self, parked: bool) {
        if self.parked == parked {
            return;
        }
        self.parked = parked;
        self.closing = None;
        if parked {
            if self.link.is_some() && self.ready {
                self.send(frame(b'P', self.focus, &[]));
            }
            self.grid = Default::default();
            self.vt = crate::terminal::AlacrittyVtBackend::new(4, 2);
        } else if self.ready {
            self.action(b'U', self.focus);
            self.refresh = Instant::now() - Duration::from_secs(6);
        }
    }
    pub fn action(&mut self, op: u8, target: u32) {
        if self.ready && !self.parked {
            self.ready = false;
            self.status = "正在同步面板";
            self.pending = Some(Instant::now());
            self.closing = None;
            self.send(frame(op, target, &[]));
        }
    }
    pub fn toggle_side(&mut self, git: bool) {
        if self.side.as_ref().is_some_and(|s| s.query.git == git) {
            self.side = None;
            return;
        }
        self.side = Some(Listing {
            query: Query {
                git,
                ..Default::default()
            },
            ..Default::default()
        });
        self.selected = 0;
        self.refresh_side();
    }
    pub fn refresh_side(&mut self) {
        if !self.ready || self.parked {
            return;
        }
        let Some(side) = &mut self.side else { return };
        self.serial += 1;
        self.refresh = Instant::now();
        side.query.serial = self.serial;
        let msg = serde_json::to_vec(&side.query).unwrap();
        self.send(frame(b'D', self.focus, &msg));
    }
    pub fn browse(&mut self, down: bool) {
        let Some(side) = &mut self.side else { return };
        if !side.query.git {
            let mut path = std::path::PathBuf::from(&side.query.path);
            if down {
                let Some((name, true)) = side.rows.get(self.selected) else {
                    return;
                };
                path.push(name);
            } else {
                path.pop();
            }
            side.query.path = path.to_string_lossy().into_owned();
            side.rows.clear();
            side.error.clear();
            self.selected = 0;
        }
        self.refresh_side();
    }
    fn send(&mut self, data: Vec<u8>) {
        if self
            .link
            .as_ref()
            .is_none_or(|l| l.send.try_send(data).is_err())
        {
            self.disconnected();
        }
    }
    pub fn input(&mut self, data: &[u8]) {
        if self.interactive() && !data.is_empty() && data.len() <= 65536 {
            self.send(frame(b'I', self.focus, data));
        }
    }
    pub fn resize(&mut self, c: u16, r: u16) {
        use crate::terminal::VtBackend;
        if self.ready && (self.vt.cols() != c || self.vt.rows() != r) {
            self.vt.resize(c, r);
            self.send(frame(b'R', self.focus, &dimensions(c, r)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn header(cols: u16, n: u32) -> Vec<u8> {
        let mut h = WORKSPACE.to_vec();
        h.extend_from_slice(Uuid::new_v4().as_bytes());
        h.extend_from_slice(&n.saturating_add(9).to_be_bytes());
        h.push(b'S');
        h.extend_from_slice(&1u32.to_be_bytes());
        h.extend_from_slice(&cols.to_be_bytes());
        h.extend_from_slice(&24u16.to_be_bytes());

        h
    }
    #[test]
    fn incomplete_or_oversized_snapshots_are_never_delivered() {
        for data in [
            header(0, 0),
            header(80, 40),
            header(80, u32::MAX),
            vec![0; 32],
        ] {
            let (tx, rx) = mpsc::sync_channel(2);
            assert!(stream(&data[..], tx, Arc::new(|| {})).is_err());
            assert!(rx.try_recv().is_err());
        }
    }
    fn test_client() -> (
        SessionClient,
        mpsc::SyncSender<Update>,
        mpsc::Receiver<Vec<u8>>,
    ) {
        let (send, rx) = mpsc::sync_channel(4);
        let (tx, recv) = mpsc::sync_channel(4);
        let s = SessionClient {
            host: "test".into(),
            name: "work".into(),
            instance: Some(Uuid::new_v4()),
            attach_only: true,
            link: Some(Link {
                send,
                recv,
                child: None,
                start: Instant::now(),
            }),
            attempts: 1,
            retry: None,
            status: "",
            vt: crate::terminal::AlacrittyVtBackend::new(80, 24),
            grid: Default::default(),
            ready: false,
            panels: vec![],
            focus: 0,
            parked: false,
            closing: None,
            side: None,
            selected: 0,
            serial: 0,
            refresh: Instant::now(),
            pending: None,
            wake: Arc::new(|| {}),
        };
        (s, tx, rx)
    }

    #[test]
    fn parking_drops_screen_and_blocks_input_until_resynced() {
        use crate::terminal::VtBackend;
        let (mut s, tx, rx) = test_client();
        let id = s.instance.unwrap();
        tx.send(Update::Snapshot(id, 3, 80, 24, vec![])).unwrap();
        s.tick();
        s.park(true);
        s.input(b"parked");
        assert_eq!(s.vt.cols(), 4);
        assert_eq!(rx.try_recv().unwrap(), frame(b'P', 3, &[]));
        s.park(false);
        s.input(b"pending");
        assert_eq!(rx.try_recv().unwrap(), frame(b'U', 3, &[]));
        assert!(rx.try_recv().is_err());
        tx.send(Update::Snapshot(id, 4, 80, 24, vec![])).unwrap();
        tx.send(Update::Bytes(3, b"old".to_vec())).unwrap();
        s.tick();
        s.input(b"ok");
        assert_eq!(rx.try_recv().unwrap(), frame(b'I', 4, b"ok"));
        assert!(!s.vt.tail_plain_text(8).join("").contains("old"));
        s.toggle_side(false);
        let stale = s.side.as_ref().unwrap().query.clone();
        s.toggle_side(true);
        tx.send(Update::Listing(
            4,
            Listing {
                query: stale,
                ..Default::default()
            },
        ))
        .unwrap();
        s.tick();
        assert!(s.side.unwrap().query.git);
    }

    #[test]
    fn replacement_session_cannot_receive_old_input() {
        let (mut s, tx, rx) = test_client();
        s.input(b"offline");
        tx.send(Update::Snapshot(Uuid::new_v4(), 1, 80, 24, vec![]))
            .unwrap();
        assert!(s.tick());
        assert!(!s.ready && s.link.is_none());
        s.input(b"offline again");
        assert!(rx.try_recv().is_err());
    }
}
