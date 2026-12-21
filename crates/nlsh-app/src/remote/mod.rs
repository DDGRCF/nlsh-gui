//! SSH carries a versioned byte stream. A UID-scoped, display-independent
//! process owns the PTY and keeps interpreting output while nobody is attached.
pub mod client;
mod host;
use anyhow::{ensure, Result};
pub use host::execute;
use std::io::{Read, Write};
pub const MAGIC: &[u8; 8] = b"NLSH0001";
pub fn valid_name(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
pub fn packet(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 4);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    out
}
pub fn size(cols: u16, rows: u16) -> Vec<u8> {
    let mut out = vec![0; 4];
    out.extend_from_slice(&cols.to_be_bytes());
    out.extend_from_slice(&rows.to_be_bytes());
    out
}
pub fn read_u32(reader: &mut impl Read) -> Result<usize> {
    let mut len = [0; 4];
    reader.read_exact(&mut len)?;
    Ok(u32::from_be_bytes(len) as usize)
}
pub fn ssh(host: &str, name: &str, mode: &str) -> Result<std::process::Command> {
    ensure!(valid_name(name), "会话名无效");
    let mut c = std::process::Command::new("ssh");
    c.args([
        "-T",
        "-oBatchMode=yes",
        "-oStrictHostKeyChecking=yes",
        "-oConnectTimeout=8",
        "-oServerAliveInterval=5",
        "-oServerAliveCountMax=2",
        "-oClearAllForwardings=yes",
        "-oForwardAgent=no",
        "-oForwardX11=no",
    ]);
    let dest = if let Some((dest, port)) = host.rsplit_once(':') {
        let p = port.parse::<u16>()?;
        ensure!(p != 0, "端口无效");
        c.arg("-p").arg(p.to_string());
        dest
    } else {
        host
    };
    let valid = |v: &str| {
        !v.is_empty()
            && v.len() <= 253
            && !v.starts_with('-')
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    let (user, addr) = dest.split_once('@').unwrap_or(("local", dest));
    ensure!(
        valid(user) && valid(addr),
        "请填写 SSH 别名或 user@host[:port]"
    );
    ensure!(matches!(mode, "list" | "attach" | "open"), "未知操作");
    c.arg("--").arg(dest).arg(format!(
        r#"exec "$HOME/.local/bin/nlsh-gui" --remote-service {mode} --session {name}"#
    ));
    Ok(c)
}
#[test]
fn validate_destinations() {
    for bad in [
        "-oProxyCommand=x",
        "host:0",
        "a@-bad",
        "a@b@c",
        "host;id",
        "$USER",
        "x:65536",
    ] {
        assert!(ssh(bad, "work", "open").is_err());
    }
    assert!(ssh("u@dev-box:2022", "work.1", "attach").is_ok());
    assert!(ssh("dev", "x;pwd", "open").is_err());
}
