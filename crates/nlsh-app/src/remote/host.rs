use super::*;
use crate::terminal::{AlacrittyVtBackend, PanePty, VtBackend};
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
    ensure!(matches!(mode, "open" | "attach" | "quit"), "未知远程操作");
    let mut stream = match UnixStream::connect_addr(&addr) {
        Ok(s) => s,
        Err(e) if mode == "open" && e.kind() == io::ErrorKind::ConnectionRefused => {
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
    crate::session::check_peer(&stream)?;
    if mode == "quit" {
        stream.write_all(b"Q")?;
        let mut reply = [0; 2];
        stream.read_exact(&mut reply)?;
        ensure!(&reply == b"OK", "宿主未确认退出");
        return Ok(());
    }
    stream.write_all(b"A")?;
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
    Attach(UnixStream),
    Quit(UnixStream),
    Bytes(Uuid, Vec<u8>),
    Resize(Uuid, u16, u16),
    Detach(Uuid),
    Output(crate::terminal::PtyMsg),
}
fn reader(mut s: UnixStream, id: Uuid, tx: &mpsc::SyncSender<Event>) -> Result<()> {
    loop {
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
fn serve(listener: UnixListener) -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(128);
    let (pt, pr) = mpsc::sync_channel(32);
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
    let pty = PanePty::spawn(
        nlsh_core::PaneId(1),
        &shell,
        &std::env::current_dir()?,
        100,
        30,
        pt,
        None,
    )?;
    let mut vt = AlacrittyVtBackend::new(100, 30);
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
            if crate::session::check_peer(&s).is_err() {
                continue;
            }
            let mut b = [0];
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            if s.read_exact(&mut b).is_err() {
                continue;
            }
            let _ = s.set_read_timeout(None);
            let e = match b[0] {
                b'A' => Event::Attach(s),
                b'Q' => Event::Quit(s),
                _ => continue,
            };
            if events.send(e).is_err() {
                break;
            }
        }
    });
    let instance = Uuid::new_v4();
    let mut active: Option<(Uuid, UnixStream)> = None;
    for event in rx {
        let current = active.as_ref().map(|(id, _)| *id);
        match event {
            Event::Attach(mut s) => {
                if active.is_some() {
                    continue;
                }
                let id = Uuid::new_v4();
                s.set_write_timeout(Some(Duration::from_secs(2)))?;
                let mut frame = MAGIC.to_vec();
                frame.extend_from_slice(instance.as_bytes());
                frame.extend_from_slice(&vt.cols().to_be_bytes());
                frame.extend_from_slice(&vt.rows().to_be_bytes());
                frame.extend_from_slice(&packet(&snapshot(&vt)));
                if s.write_all(&frame).is_err() {
                    continue;
                }
                let events = tx.clone();
                let reader_socket = s.try_clone()?;
                thread::spawn(move || {
                    let _ = reader(reader_socket, id, &events);
                    let _ = events.send(Event::Detach(id));
                });
                active = Some((id, s));
            }
            Event::Quit(mut s) => {
                pty.shutdown();
                s.write_all(b"OK")?;
                break;
            }
            Event::Detach(id) if current == Some(id) => {
                active = None;
            }
            Event::Resize(id, c, r) if current == Some(id) => {
                vt.resize(c, r);
                pty.resize(c, r);
            }
            Event::Bytes(id, b) if current == Some(id) => pty.write_bytes(&b),
            Event::Output(msg) => {
                if msg.eof {
                    break;
                }
                vt.feed(&msg.bytes);
                if let Some((_, s)) = &mut active {
                    if s.write_all(&msg.bytes).is_err() {
                        let _ = s.shutdown(std::net::Shutdown::Both);
                        active = None;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}
