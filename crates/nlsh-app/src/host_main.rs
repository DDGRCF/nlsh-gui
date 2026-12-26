//! 独立的无图形 SSH 宿主，复用桌面版的终端和会话协议。
use anyhow::{ensure, Result};
use std::io::{Read, Write};

mod peer;
#[allow(dead_code)]
mod native;
#[path = "remote/protocol.rs"]
#[allow(dead_code)]
mod protocol;
#[allow(dead_code, unused_imports)]
mod terminal;
use protocol::*;
#[path = "remote/host.rs"]
mod host;

fn main() -> Result<()> {
    native::manual::dispatch()?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        args.len() == 4 && args[0] == "--remote-service" && args[2] == "--session",
        "需要指定远程操作和会话"
    );
    host::execute(&args[1], &args[3])
}
