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
    wake: Arc<dyn Fn() + Send + Sync>,
}
pub enum Update {
    Uploading,
    Failed(&'static str),
    Snapshot(Uuid, u16, u16, Vec<u8>),
    Bytes(Vec<u8>),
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
    let mut header = [0; 28];
    reader.read_exact(&mut header)?;
    ensure!(&header[..8] == MAGIC, "不兼容的远程协议");
    let id = Uuid::from_slice(&header[8..24])?;
    let cols = u16::from_be_bytes([header[24], header[25]]);
    let rows = u16::from_be_bytes([header[26], header[27]]);
    let n = read_u32(&mut reader)?;
    ensure!(
        (4..=500).contains(&cols) && (2..=200).contains(&rows) && n <= 8 * 1024 * 1024,
        "无效快照"
    );
    let mut snapshot = vec![0; n];
    reader.read_exact(&mut snapshot)?;
    if send
        .send(Update::Snapshot(id, cols, rows, snapshot))
        .is_err()
    {
        return Ok(());
    }
    wake();
    let mut buf = [0; 16384];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 || send.send(Update::Bytes(buf[..n].to_vec())).is_err() {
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
                "attach"
            } else {
                "open"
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
                    let data = upload(&code == b"NLSHGZIP").map_err(|_| "本地缺少 nlsh-host，请重新构建或安装")?;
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
        let mut dirty = false;
        for _ in 0..32 {
            let Some(link) = &self.link else { break };
            if !self.ready && link.start.elapsed() > TIMEOUT {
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
                Ok(Update::Snapshot(id, c, r, bytes)) => {
                    if self.instance.is_some_and(|old| old != id) {
                        self.status = "会话已更换 · 请重新选择主机";
                        self.link = None;
                        return true;
                    }
                    self.vt = crate::terminal::AlacrittyVtBackend::new(c, r);
                    self.vt.feed(&bytes);
                    self.instance = Some(id);
                    self.ready = true;
                    self.attempts = 0;
                    self.status = "已连接";
                }
                Ok(Update::Bytes(bytes)) => self.vt.feed(&bytes),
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
        if self.ready && !data.is_empty() && data.len() <= 65536 {
            self.send(packet(data));
        }
    }
    pub fn resize(&mut self, c: u16, r: u16) {
        use crate::terminal::VtBackend;
        if self.ready && (self.vt.cols() != c || self.vt.rows() != r) {
            self.vt.resize(c, r);
            self.send(size(c, r));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn header(cols: u16, n: u32) -> Vec<u8> {
        let mut h = MAGIC.to_vec();
        h.extend_from_slice(Uuid::new_v4().as_bytes());
        h.extend_from_slice(&cols.to_be_bytes());
        h.extend_from_slice(&24u16.to_be_bytes());
        h.extend_from_slice(&n.to_be_bytes());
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
    #[test]
    fn replacement_session_cannot_receive_old_input() {
        let (send, rx) = mpsc::sync_channel(4);
        let (tx, recv) = mpsc::sync_channel(4);
        let mut s = SessionClient {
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
            wake: Arc::new(|| {}),
        };
        s.input(b"offline");
        tx.send(Update::Snapshot(Uuid::new_v4(), 80, 24, vec![]))
            .unwrap();
        assert!(s.tick());
        assert!(!s.ready && s.link.is_none());
        s.input(b"offline again");
        assert!(rx.try_recv().is_err());
    }
}
