//! SSH carries a versioned byte stream. A UID-scoped, display-independent
//! process owns the PTY and keeps interpreting output while nobody is attached.
pub mod client;
mod host;
use anyhow::{ensure, Result};
pub use host::execute;
use std::io::{Read, Write};
mod protocol;
pub use protocol::*;
static CONTROL_DIR: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn init_control_dir() {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::geteuid() };
    let dir = format!("/run/user/{uid}");
    if std::fs::symlink_metadata(&dir)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
    {
        let _ = CONTROL_DIR.set(dir);
    }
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
    ensure!(
        matches!(mode, "list" | "attach" | "open" | "workspace" | "resume"),
        "未知操作"
    );
    if let Some(dir) = CONTROL_DIR.get() {
        // %C 区分实际主机、端口、用户。额外区分不同的 SSH 别名及会话进程。
        use sha2::{Digest, Sha256};
        let key = format!("{:x}", Sha256::digest(host.as_bytes()));
        let pid = std::process::id();
        c.args(["-oControlMaster=auto", "-oControlPersist=60"])
            .arg(format!("-oControlPath={dir}/nlsh-{pid}-{}-%C", &key[..16]));
    }
    let script = include_str!("bootstrap.sh").replace(char::from(39), "'\\''");
    let arch = std::env::consts::ARCH;
    let version = env!("CARGO_PKG_VERSION");
    c.arg("--").arg(dest).arg(format!(
        "exec sh -c '{script}' nlsh {arch} {version}-w2 {mode} --session {name}"
    ));
    Ok(c)
}

pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

pub fn upload(compress: bool) -> Result<Vec<u8>> {
    use sha2::{Digest, Sha256};
    let path = std::env::current_exe()?.with_file_name("nlsh-host");
    let data =
        std::fs::read(path).map_err(|_| anyhow::anyhow!("本地缺少 nlsh-host，请重新构建或安装"))?;
    let digest = Sha256::digest(&data);
    let data = if compress {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(4));
        encoder.write_all(&data)?;
        encoder.finish()?
    } else {
        data
    };
    let mut packet = format!("{} {digest:x}\n", data.len()).into_bytes();
    packet.extend(data);
    Ok(packet)
}

pub fn handshake_error(code: &[u8; 8]) -> &'static str {
    match code {
        b"NLSHARCH" => "远端系统或架构不兼容",
        b"NLSHDEPS" => "远端宿主无法运行，请检查运行库和执行权限",
        _ => "远端响应异常，请检查登录脚本",
    }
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
