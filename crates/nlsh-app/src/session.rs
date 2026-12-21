//! Linux 抽象 Unix 套接字随宿主进程退出自动回收，不在磁盘存放终端内容。
use crate::ui::controller::UserEvent;
use anyhow::{bail, ensure, Context, Result};
use std::{
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        linux::net::SocketAddrExt,
        unix::{
            net::{SocketAddr, UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub enum Action {
    Attach = 1,
    Detach,
    Status,
    Quit,
}

fn prefix() -> String {
    let display = std::env::var("WAYLAND_DISPLAY")
        .or_else(|_| std::env::var("DISPLAY"))
        .unwrap_or_default();
    format!("nlsh.{}.{display}/", unsafe { libc::geteuid() })
}

pub fn list() -> Result<()> {
    let prefix = format!("@{}", prefix());
    let table = std::fs::read("/proc/net/unix")?;
    let mut names = Vec::new();
    for line in String::from_utf8_lossy(&table).lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.get(3) != Some(&"00010000") {
            continue;
        }
        if let Some(name) = fields.get(7).and_then(|s| s.strip_prefix(&prefix)) {
            if address(name).is_ok() {
                names.push(name.to_owned());
            }
        }
    }
    names.sort();
    for name in names {
        match request(&address(&name)?, Action::Status) {
            Ok(Some(status)) => println!("{name}  {status}"),
            Ok(None) => {}
            Err(e) => eprintln!("{name}  {e}"),
        }
    }
    Ok(())
}

fn address(name: &str) -> Result<SocketAddr> {
    ensure!(
        !name.is_empty()
            && name.len() <= 48
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || "-_.".contains(c)),
        "会话名限 48 字节，支持文字、数字、点、下划线和连字符"
    );
    let tag = format!("{}{name}", prefix());
    Ok(SocketAddr::from_abstract_name(tag.as_bytes())?)
}
pub(crate) fn check_peer(stream: &UnixStream) -> Result<()> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of_val(&cred) as libc::socklen_t;
    // SAFETY: cred 的地址、大小及已连接的套接字在本次系统调用期间有效。
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    ensure!(
        rc == 0 && cred.uid == unsafe { libc::geteuid() },
        "会话所属用户不匹配"
    );
    Ok(())
}
fn request(addr: &SocketAddr, action: Action) -> Result<Option<String>> {
    let mut stream = match UnixStream::connect_addr(addr) {
        Ok(s) => s,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) =>
        {
            return Ok(None)
        }
        Err(e) => return Err(e.into()),
    };
    check_peer(&stream)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.write_all(&[action as u8])?;
    let mut response = String::new();
    stream.take(1024).read_to_string(&mut response)?;
    ensure!(response.starts_with("OK "), "会话请求失败 {response}");
    Ok(Some(response[3..].to_string()))
}

const MAX_AGENT: usize = 32768;
const MAX_RESPONSE: u64 = 4 * 1024 * 1024;

pub fn agent(name: &str, raw: String) -> Result<serde_json::Value> {
    let mut data = raw.into_bytes();
    if data == b"-" {
        data.clear();
        io::stdin()
            .take(MAX_AGENT as u64 + 1)
            .read_to_end(&mut data)?;
    }
    ensure!(
        !data.is_empty() && data.len() <= MAX_AGENT,
        "请求大小应为 1 至 32768 字节"
    );
    // Read in the caller's process only. A socket client cannot request host files.
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&data) {
        if v["op"] == "session_read" {
            use nlsh_telemetry::history;
            let result = (|| -> Result<_> {
                let env = std::env::var(history::ENV).context("当前面板没有交接会话")?;
                let sources: Vec<history::Reference> = serde_json::from_str(&env)?;
                history::read(&sources, v)
            })();
            return Ok(match result {
                Ok(page) => serde_json::json!({"ok":true,"result":page}),
                Err(e) => serde_json::json!({"ok":false,"code":"rejected","error":e.to_string()}),
            });
        }
    }
    let mut stream = UnixStream::connect_addr(&address(name)?).context("无法连接现有会话")?;
    check_peer(&stream)?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.write_all(&[5])?;
    stream.write_all(&(data.len() as u32).to_be_bytes())?;
    stream.write_all(&data)?;
    let mut reply = Vec::new();
    stream.take(MAX_RESPONSE + 1).read_to_end(&mut reply)?;
    ensure!(reply.len() as u64 <= MAX_RESPONSE, "响应过大");
    Ok(serde_json::from_slice(&reply)
        .context("未收到有效响应，请检查宿主版本及状态，勿直接重试写操作")?)
}

pub fn launch(name: &str, action: Option<Action>) -> Result<()> {
    let addr = address(name)?;
    if let Some(reply) = request(&addr, action.unwrap_or(Action::Attach))? {
        println!("{name}  {reply}");
        return Ok(());
    }
    ensure!(action.is_none(), "找不到运行中的会话 {name}");
    // 宿主独立于启动终端，关闭启动终端不会向它发送 SIGHUP。
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("--session-host")
        .args(std::env::args_os().skip(1))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: exec 前仅调用异步信号安全的 setsid。
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let mut child = cmd.spawn().context("无法启动会话宿主")?;
    let start = Instant::now();
    loop {
        if let Some(reply) = request(&addr, Action::Status)? {
            println!("{name}  {reply}");
            return Ok(());
        }
        if let Some(code) = child.try_wait()? {
            bail!("会话启动失败 {code}，可用 --no-persist 前台运行查看错误")
        }
        ensure!(
            start.elapsed() < Duration::from_secs(30),
            "会话仍在启动，请稍后用 --status 检查"
        );
        std::thread::sleep(Duration::from_millis(60));
    }
}

pub fn bind(name: &str) -> Result<UnixListener> {
    UnixListener::bind_addr(&address(name)?).context("无法绑定会话，可能已在运行")
}

fn serve(mut stream: UnixStream, proxy: &EventLoopProxy<UserEvent>) -> Result<()> {
    check_peer(&stream)?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut buf = [0];
    stream.read_exact(&mut buf)?;
    if buf[0] == 5 {
        stream.set_write_timeout(Some(Duration::from_secs(3)))?;
        let mut len = [0u8; 4];
        stream.read_exact(&mut len)?;
        let n = u32::from_be_bytes(len) as usize;
        ensure!((1..=MAX_AGENT).contains(&n), "请求长度无效");
        let mut body = vec![0u8; n];
        stream.read_exact(&mut body)?;
        let (tx, rx) = mpsc::channel();
        proxy
            .send_event(UserEvent::Agent(body, Instant::now(), tx))
            .map_err(|_| anyhow::anyhow!("会话已退出"))?;
        stream.write_all(rx.recv_timeout(Duration::from_secs(25))?.as_bytes())?;
        return Ok(());
    }
    let action = match buf[0] {
        1 => Action::Attach,
        2 => Action::Detach,
        3 => Action::Status,
        4 => Action::Quit,
        _ => bail!("未知会话请求"),
    };
    let (tx, rx) = mpsc::channel();
    proxy
        .send_event(UserEvent::Session(action, tx))
        .map_err(|_| anyhow::anyhow!("会话已结束"))?;
    let reply = rx.recv_timeout(Duration::from_secs(25))?;
    stream.write_all(reply.as_bytes())?;
    Ok(())
}

pub fn listen(listener: UnixListener, proxy: EventLoopProxy<UserEvent>) -> Result<()> {
    std::thread::Builder::new()
        .name("nlsh-session".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                if let Err(e) = serve(stream, &proxy) {
                    tracing::debug!("会话控制请求失败 {e}");
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_address_lifetime() {
        for bad in ["", "a/b", "a b", "../x", "a\nb", &"x".repeat(49)] {
            assert!(address(bad).is_err());
        }
        let name = format!("测试-{}", uuid::Uuid::new_v4());
        let host = bind(&name).unwrap();
        assert!(bind(&name).is_err());
        let stream = UnixStream::connect_addr(&address(&name).unwrap()).unwrap();
        let peer = host.accept().unwrap().0;
        check_peer(&stream).unwrap();
        check_peer(&peer).unwrap();
        drop((peer, stream, host));
        assert!(request(&address(&name).unwrap(), Action::Status)
            .unwrap()
            .is_none());
        assert!(bind(&name).is_ok());
    }
}
