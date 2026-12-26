use super::*;
#[path = "browse.rs"]
mod browse;
use crate::terminal::{AlacrittyVtBackend, PanePty, VtBackend};
use nlsh_core::{AgentActivity as State, AgentKind as Agent};
use std::{collections::BTreeMap, time::Instant};
use std::{
    io,
    os::{
        linux::net::SocketAddrExt,
        unix::{
            net::{SocketAddr, UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};
use uuid::Uuid;
fn prefix() -> String {
    format!("nlsh.headless.v1.{}/", unsafe { libc::geteuid() })
}
fn address(name: &str) -> Result<SocketAddr> {
    ensure!(valid_name(name), "无效会话名");
    Ok(SocketAddr::from_abstract_name(
        format!("{}{name}", prefix()).as_bytes(),
    )?)
}
pub fn execute(mode: &str, name: &str) -> Result<()> {
    let addr = address(name)?;
    if mode == "protocol" {
        println!("NLSH0002");
        return Ok(());
    }
    let modern = matches!(mode, "workspace" | "resume");
    if mode == "serve" {
        return serve(UnixListener::bind_addr(&addr)?);
    }
    if mode == "list" {
        let key = format!("@{}", prefix());
        for line in std::fs::read_to_string("/proc/net/unix")?.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.get(3) == Some(&"00010000") {
                if let Some(n) = fields
                    .get(7)
                    .and_then(|s| s.strip_prefix(&key))
                    .filter(|n| valid_name(n))
                {
                    println!("{n}");
                }
            }
        }
        return Ok(());
    }
    ensure!(
        modern || matches!(mode, "open" | "attach" | "quit"),
        "未知远程操作"
    );
    let mut stream = match UnixStream::connect_addr(&addr) {
        Ok(s) => s,
        Err(e)
            if matches!(mode, "workspace" | "open")
                && e.kind() == io::ErrorKind::ConnectionRefused =>
        {
            let mut child = Command::new(std::env::current_exe()?)
                .args(["--remote-service", "serve", "--session", name])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()?;
            let mut tries = 0;
            loop {
                thread::sleep(Duration::from_millis(25));
                if let Ok(s) = UnixStream::connect_addr(&addr) {
                    break s;
                }
                tries += 1;
                ensure!(
                    tries < 120 && child.try_wait()?.is_none(),
                    "无法启动远程宿主"
                );
            }
        }
        Err(e) => return Err(e.into()),
    };
    crate::peer::check_peer(&stream)?;
    if mode == "quit" {
        stream.write_all(b"Q")?;
        let mut reply = [0; 2];
        stream.read_exact(&mut reply)?;
        ensure!(&reply == b"OK", "宿主未确认退出");
        return Ok(());
    }
    stream.write_all(if modern { b"W" } else { b"A" })?;
    let mut input = stream.try_clone()?;
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut input);
        let _ = input.shutdown(std::net::Shutdown::Both);
    });
    let mut buf = [0; 16384];
    let mut out = io::stdout().lock();
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        out.write_all(&buf[..n])?;
        out.flush()?;
    }
}
enum Event {
    Attach(UnixStream, bool),
    Command(Uuid, u8, u32, Vec<u8>),
    Listing(Uuid, u32, Listing),
    Quit(UnixStream),
    Bytes(Uuid, Vec<u8>),
    Resize(Uuid, u16, u16),
    Detach(Uuid),
    Output(crate::terminal::PtyMsg),
}
fn reader(mut s: UnixStream, id: Uuid, modern: bool, tx: &mpsc::SyncSender<Event>) -> Result<()> {
    loop {
        if modern {
            let (op, target, data) = read_frame(&mut s, 65536)?;
            if tx.send(Event::Command(id, op, target, data)).is_err() {
                return Ok(());
            }
            continue;
        }
        let n = read_u32(&mut s)?;
        ensure!(n <= 65536, "输入过长");
        let event = if n == 0 {
            let mut sz = [0; 4];
            s.read_exact(&mut sz)?;
            Event::Resize(
                id,
                u16::from_be_bytes([sz[0], sz[1]]).clamp(4, 500),
                u16::from_be_bytes([sz[2], sz[3]]).clamp(2, 200),
            )
        } else {
            let mut b = vec![0; n];
            s.read_exact(&mut b)?;
            Event::Bytes(id, b)
        };
        if tx.send(event).is_err() {
            return Ok(());
        }
    }
}
fn snapshot(vt: &AlacrittyVtBackend) -> Vec<u8> {
    use std::fmt::Write;
    let g = vt.snapshot();
    let mut s = String::from("\x1bc");
    if g.is_alt_screen {
        s.push_str("\x1b[?1049h");
    }
    let mut prev = None;
    for (y, row) in g.cells.chunks(g.cols as usize).enumerate() {
        let _ = write!(s, "\x1b[{};1H", y + 1);
        for cell in row {
            if cell.wide_spacer {
                continue;
            }
            let style = (cell.fg, cell.bg, cell.bold, cell.italic, cell.underline);
            if prev != Some(style) {
                let [r, g, b, _] = cell.fg;
                let [u, v, w, _] = cell.bg;
                let _ = write!(
                    s,
                    "\x1b[0;38;2;{r};{g};{b};48;2;{u};{v};{w}{}{}{}m",
                    if cell.bold { ";1" } else { "" },
                    if cell.italic { ";3" } else { "" },
                    if cell.underline { ";4" } else { "" }
                );
                prev = Some(style);
            }
            s.push(if cell.ch.is_control() { ' ' } else { cell.ch });
        }
    }
    let _ = write!(s, "\x1b[0m\x1b[{};{}H", g.cursor_row + 1, g.cursor_col + 1);
    // Preserve application-selected cursor shapes across a detach and reattach.
    use alacritty_terminal::vte::ansi::CursorShape;
    s.push_str(match g.cursor_shape {
        CursorShape::Block | CursorShape::HollowBlock => "\x1b[2 q",
        CursorShape::Underline => "\x1b[4 q",
        _ => "\x1b[6 q",
    });
    if !g.cursor_visible {
        s.push_str("\x1b[?25l");
    }
    s.into_bytes()
}

struct Pane {
    pty: PanePty,
    vt: AlacrittyVtBackend,
    shell: State,
}
impl Pane {
    fn new(
        id: u32,
        cwd: &std::path::Path,
        pt: &mpsc::SyncSender<crate::terminal::PtyMsg>,
        cols: u16,
        rows: u16,
    ) -> Result<Self> {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
        let pty = PanePty::spawn(
            nlsh_core::PaneId(id),
            &shell,
            cwd,
            cols,
            rows,
            pt.clone(),
            None,
        )?;
        let mut vt = AlacrittyVtBackend::new(cols, rows);
        vt.limit_history(0);
        Ok(Self {
            pty,
            vt,
            shell: State::Idle,
        })
    }
    fn status(&self) -> (Agent, State) {
        self.pty.manual().unwrap_or((Agent::Shell, self.shell))
    }
    fn resize(&mut self, c: u16, r: u16) {
        self.vt.resize(c, r);
        self.pty.resize(c, r);
    }
}
struct Attachment {
    id: Uuid,
    socket: UnixStream,
    modern: bool,
    parked: bool,
}
impl Attachment {
    fn send(&mut self, op: u8, pane: u32, data: &[u8]) {
        let result = if self.modern {
            self.socket.write_all(&frame(op, pane, data))
        } else if op == b'B' {
            self.socket.write_all(data)
        } else {
            Ok(())
        };
        if result.is_err() {
            let _ = self.socket.shutdown(std::net::Shutdown::Both);
        }
    }
    fn sync(&mut self, panes: &BTreeMap<u32, Pane>, focus: u32, full: bool) {
        if !self.modern {
            return;
        }
        let panels: Vec<_> = panes
            .iter()
            .map(|(&id, p)| {
                let (agent, state) = p.status();
                Panel {
                    id,
                    agent: agent.as_str().into(),
                    state: state.zh_label().into(),
                }
            })
            .collect();
        self.send(b'M', focus, &serde_json::to_vec(&panels).unwrap());
        if full && !self.parked {
            let vt = &panes[&focus].vt;
            let mut data = dimensions(vt.cols(), vt.rows()).to_vec();
            data.extend(snapshot(vt));
            self.send(b'S', focus, &data);
        }
    }
}
fn serve(listener: UnixListener) -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(128);
    let (pt, pr) = mpsc::sync_channel(32);
    let mut focus = 1;
    let mut next_id = 2;
    let mut panes = BTreeMap::from([(
        focus,
        Pane::new(focus, &std::env::current_dir()?, &pt, 100, 30)?,
    )]);
    let events = tx.clone();
    thread::spawn(move || {
        for msg in pr {
            if events.send(Event::Output(msg)).is_err() {
                break;
            }
        }
    });
    let events = tx.clone();
    thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            if crate::peer::check_peer(&s).is_err() {
                continue;
            }
            let mut b = [0];
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            if s.read_exact(&mut b).is_err() {
                continue;
            }
            let _ = s.set_read_timeout(None);
            let e = match b[0] {
                b'A' | b'W' => Event::Attach(s, b[0] == b'W'),
                b'Q' => Event::Quit(s),
                _ => continue,
            };
            if events.send(e).is_err() {
                break;
            }
        }
    });
    let instance = Uuid::new_v4();
    let mut active: Option<Attachment> = None;
    let mut browsing = false;
    let mut poll = Instant::now();
    loop {
        let mut changed = false;
        let mut full = false;
        let mut remove = None;
        if poll.elapsed() >= Duration::from_millis(150) {
            poll = Instant::now();
            for p in panes.values_mut() {
                let before = p.status();
                p.pty.poll_manual();
                changed |= p.status() != before;
            }
            if changed {
                if let Some(a) = &mut active {
                    a.sync(&panes, focus, false);
                }
                changed = false;
            }
        }
        let current = active.as_ref().map(|a| a.id);
        let Ok(event) = rx.recv_timeout(Duration::from_millis(150)) else {
            continue;
        };
        match event {
            Event::Attach(mut s, modern) => {
                if active.is_some() || (!modern && panes.len() != 1) {
                    continue;
                }
                let id = Uuid::new_v4();
                s.set_write_timeout(Some(Duration::from_secs(2)))?;
                let mut header = if modern { WORKSPACE } else { MAGIC }.to_vec();
                header.extend_from_slice(instance.as_bytes());
                if !modern {
                    let vt = &panes[&focus].vt;
                    header.extend(dimensions(vt.cols(), vt.rows()));
                    header.extend(packet(&snapshot(vt)));
                }
                if s.write_all(&header).is_err() {
                    continue;
                }
                let events = tx.clone();
                let reader_socket = s.try_clone()?;
                thread::spawn(move || {
                    let _ = reader(reader_socket, id, modern, &events);
                    let _ = events.send(Event::Detach(id));
                });
                active = Some(Attachment {
                    id,
                    socket: s,
                    modern,
                    parked: false,
                });
                full = true;
            }
            Event::Quit(mut s) => {
                drop(panes);
                s.write_all(b"OK")?;
                break;
            }
            Event::Detach(id) if current == Some(id) => active = None,
            Event::Resize(id, c, r) if current == Some(id) => {
                panes.get_mut(&focus).unwrap().resize(c, r)
            }
            Event::Bytes(id, b) if current == Some(id) => panes[&focus].pty.write_bytes(&b),
            Event::Command(id, op, target, data) if current == Some(id) => {
                let a = active.as_mut().unwrap();
                match op {
                    b'P' => a.parked = true,
                    b'U' => {
                        a.parked = false;
                        full = true;
                    }
                    _ if a.parked => continue,
                    b'F' => {
                        if panes.contains_key(&target) {
                            focus = target;
                        }
                        full = true;
                    }
                    _ if target != focus => continue,
                    b'I' => panes[&focus].pty.write_bytes(&data),
                    b'R' if data.len() == 4 => {
                        panes.get_mut(&focus).unwrap().resize(
                            u16::from_be_bytes([data[0], data[1]]).clamp(4, 500),
                            u16::from_be_bytes([data[2], data[3]]).clamp(2, 200),
                        );
                    }
                    b'N' => {
                        let p = &panes[&focus];
                        if panes.len() < MAX_PANES {
                            if let Ok(cwd) = browse::cwd(p.pty.child_pid) {
                                if let Ok(new) =
                                    Pane::new(next_id, &cwd, &pt, p.vt.cols(), p.vt.rows())
                                {
                                    panes.insert(next_id, new);
                                    focus = next_id;
                                    next_id += 1;
                                }
                            }
                        }
                        full = true;
                    }
                    b'X' => remove = Some(focus),
                    b'D' if data.len() <= 8192 => {
                        let Ok(query) = serde_json::from_slice::<Query>(&data) else {
                            continue;
                        };
                        if browsing {
                            let reply = Listing {
                                query,
                                error: "正在刷新".into(),
                                ..Default::default()
                            };
                            a.send(b'D', focus, &serde_json::to_vec(&reply)?);
                        } else {
                            browsing = true;
                            let events = tx.clone();
                            let pid = panes[&focus].pty.child_pid;
                            thread::spawn(move || {
                                let _ = events.send(Event::Listing(
                                    id,
                                    target,
                                    browse::run(pid, query),
                                ));
                            });
                        }
                    }
                    _ => {}
                }
            }
            Event::Listing(id, target, list) => {
                browsing = false;
                if let Some(a) = active
                    .as_mut()
                    .filter(|a| a.id == id && !a.parked && target == focus)
                {
                    a.send(b'D', focus, &serde_json::to_vec(&list)?);
                }
            }
            Event::Output(msg) => {
                let target = msg.pane_id.0;
                let Some(p) = panes.get_mut(&target) else {
                    continue;
                };
                if msg.eof {
                    remove = Some(target);
                } else {
                    p.vt.feed(&msg.bytes);
                    let before = p.status();
                    for ev in msg.osc_events {
                        use crate::terminal::OscEvent;
                        p.shell = match ev {
                            OscEvent::CmdStart => State::Running,
                            OscEvent::CmdFinished(Some(code)) if code != 0 => State::Error,
                            OscEvent::CmdFinished(_) => State::Idle,
                            _ => continue,
                        };
                    }
                    changed = before != p.status();
                    if let Some(a) = active.as_mut().filter(|a| !a.parked && target == focus) {
                        a.send(b'B', target, &msg.bytes);
                    }
                }
            }
            _ => {}
        }
        if let Some(target) = remove {
            let old = panes.remove(&target);
            if panes.is_empty() {
                if let Some(a) = &mut active {
                    a.send(b'E', target, b"");
                }
                drop(old);
                break;
            }
            thread::spawn(move || drop(old));
            changed = true;
            if target == focus {
                focus = *panes.keys().next().unwrap();
                full = true;
            }
        }
        if let Some(a) = active.as_mut().filter(|_| full || changed) {
            a.sync(&panes, focus, full);
        }
    }
    Ok(())
}
