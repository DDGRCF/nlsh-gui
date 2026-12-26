use crate::terminal::shell_hook::{
    create_hook_rcfile, create_zsh_hook_dir, HookRcGuard, OscEvent, OscStreamParser,
};
use anyhow::{Context, Result};
use nlsh_core::PaneId;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

pub(crate) static GUI_DRIVER_FILTER: AtomicBool = AtomicBool::new(false);

#[derive(Debug)]
pub struct PtyMsg {
    // An in-place launch can reuse a pane while the previous reader drains.
    pub child_pid: Option<u32>,
    pub pane_id: PaneId,
    pub bytes: Vec<u8>,
    pub eof: bool,
    pub osc_events: Vec<OscEvent>,
}

pub struct PanePty {
    pub pane_id: PaneId,
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    pub child_pid: Option<u32>,
    closing: Arc<AtomicBool>,
    warnings: Option<Arc<AtomicBool>>,
    _hook_guard: Option<HookRcGuard>,
    relay: Option<crate::native::manual::Relay>,
    pub sources: Vec<nlsh_telemetry::history::Reference>,
}

impl PanePty {
    pub fn spawn(
        pane_id: PaneId,
        shell: &str,
        cwd: &Path,
        cols: u16,
        rows: u16,
        tx: mpsc::SyncSender<PtyMsg>,
        wake_cb: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self> {
        Self::spawn_with_agent(pane_id, shell, cwd, cols, rows, tx, wake_cb, &[], Vec::new(), &[])
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_agent(
        pane_id: PaneId, shell: &str, cwd: &Path, cols: u16, rows: u16,
        tx: mpsc::SyncSender<PtyMsg>, wake_cb: Option<Arc<dyn Fn() + Send + Sync>>,
        argv: &[String],
        sources: Vec<nlsh_telemetry::history::Reference>,
        env: &[(String,String)],
    ) -> Result<Self> {
        Self::spawn_logged(pane_id,shell,cwd,cols,rows,tx,wake_cb,argv,sources,None,env)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_logged(
        pane_id: PaneId, shell: &str, cwd: &Path, cols: u16, rows: u16,
        tx: mpsc::SyncSender<PtyMsg>, wake_cb: Option<Arc<dyn Fn() + Send + Sync>>,
        argv: &[String], sources: Vec<nlsh_telemetry::history::Reference>,
        mut log: Option<std::fs::File>,
        env: &[(String,String)],
    ) -> Result<Self> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(2),
                cols: cols.max(4),
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("创建 PTY 失败")?;

        let mut cmd = CommandBuilder::new(argv.first().map(String::as_str).unwrap_or(shell));
        // GUI 的低功耗驱动选择不能改变面板内应用的显卡选择。
        if GUI_DRIVER_FILTER.load(Ordering::Relaxed) {
            cmd.env_remove("VK_LOADER_DRIVERS_SELECT");
        }
        cmd.env_remove("NLSH_ACTIVITY");
        for (key,value) in env { cmd.env(key,value); }
        cmd.env_remove(nlsh_telemetry::history::ENV);
        if !sources.is_empty() {
            let refs = serde_json::to_string(&sources)?;
            anyhow::ensure!(refs.len() < 65536, "交接链过长");
            cmd.env(nlsh_telemetry::history::ENV, refs);
            cmd.env("NLSH_GUI_BIN", std::env::current_exe()?);
        }
        if !argv.is_empty() {
            // The handoff target owns the PTY. Keep the prompt a single literal argument.
            if log.is_some() {
                // Keep expanded env values out of the supervisor's public argv.
                anyhow::ensure!(argv.len()==3 && argv[0]=="/bin/bash" && argv[1]=="-c", "无效运行计划");
                cmd.env("NLSH_RUN_SCRIPT", &argv[2]);
                cmd.arg("-c");
                cmd.arg(r#"plan=$NLSH_RUN_SCRIPT; unset NLSH_RUN_SCRIPT; eval "$plan""#);
            } else {
                for arg in &argv[1..] { cmd.arg(arg); }
            }
            anyhow::ensure!(cwd.is_dir(), "工作目录不可用");
        }
        if cwd.exists() {
            cmd.cwd(cwd);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let shell_name = Path::new(shell)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let hook_guard = if !argv.is_empty() { None } else if shell_name == "bash" {
            if let Some(g) = create_hook_rcfile() {
                cmd.arg("--rcfile");
                cmd.arg(g.path());
                Some(g)
            } else {
                None
            }
        } else if shell_name == "zsh" {
            if let Some(g) = create_zsh_hook_dir() {
                match std::env::var_os("ZDOTDIR") {
                    Some(orig) => {
                        cmd.env("__NLSH_HAD_ZDOTDIR", "1");
                        cmd.env("__NLSH_ORIG_ZDOTDIR", orig);
                    }
                    None => {
                        cmd.env("__NLSH_HAD_ZDOTDIR", "0");
                    }
                }
                cmd.env("ZDOTDIR", g.path());
                Some(g)
            } else {
                None
            }
        } else {
            None
        };

        cmd.env_remove("NLSH_NATIVE_ADDR");
        cmd.env_remove("NLSH_NATIVE_BIN");
        let relay = if hook_guard.is_some() {
            Some(crate::native::manual::Relay::install(&mut cmd)?)
        } else {
            None
        };
        let child = pair.slave.spawn_command(cmd).with_context(|| format!("启动 {} 失败", argv.first().map_or(shell, String::as_str)))?;
        let child_pid = child.process_id();
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().context("克隆 PTY reader 失败")?;
        let writer = pair.master.take_writer().context("获取 PTY writer 失败")?;

        let closing = Arc::new(AtomicBool::new(false));
        let reader_closing = closing.clone();
        let warnings=log.as_ref().map(|_|Arc::new(AtomicBool::new(false)));
        let flagged=warnings.clone();
        std::thread::Builder::new()
            .name(format!("pty-read-{pane_id}"))
            .spawn(move || {
                let mut osc = OscStreamParser::new();
                let mut diagnostics=flagged.as_ref().map(|_|super::diagnostics::Warnings::default());
                let mut buf = [0u8; 8192];
                loop {
                    let result = reader.read(&mut buf);
                    if reader_closing.load(Ordering::Relaxed) { break; }
                    match result {
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Ok(0) | Err(_) => {
                            if let (Some(scan),Some(flag))=(&mut diagnostics,&flagged) {
                                if scan.feed(&[]) {flag.store(true,Ordering::Relaxed);}
                            }
                            // EOF is a wakeup hint. Only try_wait may decide to close the pane.
                            if tx.send(PtyMsg { pane_id, child_pid, bytes: vec![], osc_events: vec![], eof: true }).is_ok() {
                                if let Some(w) = &wake_cb { w(); }
                            }
                            break;
                        }
                        Ok(n) => {
                            let bytes = buf[..n].to_vec();
                            let osc_events = if let Some(file) = &mut log {
                                if let (Some(scan),Some(flag))=(&mut diagnostics,&flagged) {
                                    if scan.feed(&bytes) {flag.store(true,Ordering::Relaxed);diagnostics=None;}
                                }
                                // Program output is data, never a shell integration event.
                                if let Err(e) = file.write_all(&bytes) {
                                    if let Some(flag)=&flagged {flag.store(true,Ordering::Relaxed);}
                                    tracing::warn!("运行日志写入失败 {e}");
                                }
                                Vec::new()
                            } else { osc.feed(&bytes) };
                            if tx
                                .send(PtyMsg {
                                    pane_id, child_pid,
                                    eof: false,
                                    bytes,
                                    osc_events,
                                })
                                .is_err()
                            {
                                break;
                            }
                            if let Some(w) = &wake_cb {
                                w();
                            }
                        }
                    }
                }
            })
            .ok();

        Ok(Self {
            pane_id,
            master: Arc::new(Mutex::new(pair.master)),
            writer: Arc::new(Mutex::new(writer)),
            child: Arc::new(Mutex::new(child)),
            child_pid,
            closing,
            warnings,
            _hook_guard: hook_guard,
            relay,
            sources,
        })
    }

    pub fn manual(&self)->Option<(nlsh_core::AgentKind,nlsh_core::AgentActivity)>{
        self.relay.as_ref().and_then(|r|r.current)
    }
    pub fn poll_manual(&mut self) -> Vec<(nlsh_core::AgentKind, nlsh_core::AgentActivity)> {
        let Some(relay) = self.relay.as_mut() else {
            return Vec::new();
        };
        relay.poll(|| self.master.lock().ok()?.process_group_leader())
    }

    pub fn has_warnings(&self) -> bool {
        self.warnings.as_ref().is_some_and(|flag|flag.load(Ordering::Relaxed))
    }

    pub fn stop_output(&self) {
        self.closing.store(true, Ordering::Relaxed);
    }

    // The shell may exit before EOF, e.g. when another process holds the
    // terminal open. Linux can signal that exact child's exit independently.
    // EOF and the periodic try_wait probe remain fallbacks on all platforms.
    pub fn watch_exit(
        &self,
        runtime: &tokio::runtime::Runtime,
        tx: mpsc::SyncSender<PtyMsg>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::{FromRawFd, OwnedFd};
            use tokio::io::{unix::AsyncFd, Interest};

            let Some(pid) = self.child_pid else { return };
            // SAFETY: pidfd_open takes a PID and flags, returning a new owned
            // descriptor on success. No other owner is created for this fd.
            let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0u32) };
            if raw < 0 { return; }
            let fd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
            let pane_id = self.pane_id;
            let child_pid = self.child_pid;
            let closing = self.closing.clone();
            runtime.spawn(async move {
                // SAFETY: OwnedFd is moved into the registration. Its file
                // description and number stay valid until AsyncFd drops it.
                let registered = unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) };
                let Ok(fd) = registered else { return };
                if fd.readable().await.is_ok() && !closing.load(Ordering::Relaxed) {
                    // This is only a wakeup hint. The UI verifies try_wait
                    // against its current PTY before changing any layout.
                    let msg = PtyMsg { pane_id, child_pid, bytes: vec![], eof: true, osc_events: vec![] };
                    if tx.try_send(msg).is_ok() { wake(); }
                }
            });
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (runtime, tx, wake);
    }

    pub fn write_bytes(&self, bytes: &[u8]) {
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }

    pub fn write_line(&self, line: &str) {
        let mut buf = line.as_bytes().to_vec();
        if !buf.ends_with(b"\n") && !buf.ends_with(b"\r") {
            buf.push(b'\r');
        }
        self.write_bytes(&buf);
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        if let Ok(m) = self.master.lock() {
            let _ = m.resize(PtySize {
                rows: rows.max(2),
                cols: cols.max(4),
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.child.lock().ok()?.try_wait().ok()?.map(|s| s.exit_code() as i32)
    }

    pub fn shutdown(&self) {
        self.stop_output();
        if let Ok(mut c) = self.child.lock() {
            if matches!(c.try_wait(), Ok(Some(_))) { return; }
            if let Err(err) = c.kill() {
                tracing::debug!("面板 {} 结束信号未送达 {err}", self.pane_id);
            }
            if let Err(err) = c.wait() {
                tracing::warn!("面板 {} 等待进程退出失败 {err}", self.pane_id);
            }
        }
    }
}

impl Drop for PanePty {
    fn drop(&mut self) {
        self.shutdown();
    }
}
