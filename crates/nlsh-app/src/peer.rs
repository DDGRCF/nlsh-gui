use anyhow::{ensure, Result};
use std::os::{fd::AsRawFd, unix::net::UnixStream};

pub(crate) fn check_peer(stream: &UnixStream) -> Result<()> {
    peer_pid(stream).map(|_| ())
}

pub(crate) fn peer_pid(stream: &UnixStream) -> Result<i32> {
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
    Ok(cred.pid)
}
