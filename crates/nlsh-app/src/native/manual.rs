//! Per-terminal relay for interactive commands launched from a shell.
//! The shell retains control of job management and its own command history.
use super::*;
use std::io::IsTerminal;
use std::os::{
    linux::net::SocketAddrExt,
    unix::{
        net::{SocketAddr, UnixListener as Listener, UnixStream},
        process::{CommandExt, ExitStatusExt},
    },
};

const AGENTS: [Agent; 4] = [Agent::Pi, Agent::Claude, Agent::OpenCode, Agent::Codex];
const STATES: [State; 8] = [
    State::Online,
    State::Idle,
    State::Running,
    State::Thinking,
    State::ToolRunning,
    State::WaitingConfirm,
    State::WaitingInput,
    State::Error,
];
pub struct Relay {
    listener: Listener,
    stream: Option<(UnixStream, i32)>,
    pub current: Option<(Agent, State)>,
}
impl Relay {
    pub fn install(cmd: &mut portable_pty::CommandBuilder) -> Result<Self> {
        let name = format!("nlsh.native.{}", uuid::Uuid::new_v4());
        let listener = Listener::bind_addr(&SocketAddr::from_abstract_name(&name)?)?;
        listener.set_nonblocking(true)?;
        let bin = std::env::current_exe()?;
        #[cfg(test)]
        let bin = bin.parent().unwrap().parent().unwrap().join("nlsh-gui");
        cmd.env("NLSH_NATIVE_BIN", bin);
        cmd.env("NLSH_NATIVE_ADDR", name);
        Ok(Self {
            listener,
            stream: None,
            current: None,
        })
    }
    pub fn poll(&mut self, foreground: impl Fn() -> Option<i32>) -> Vec<(Agent, State)> {
        let mut out = Vec::new();
        for _ in 0..8 {
            let Ok((stream, _)) = self.listener.accept() else {
                break;
            };
            let Ok(pid) = crate::peer::peer_pid(&stream) else {
                continue;
            };
            // Only the foreground process group of this PTY can claim this panel.
            if foreground() != Some(unsafe { libc::getpgid(pid) })
                || stream.set_nonblocking(true).is_err()
            {
                continue;
            }
            self.stream = Some((stream, pid));
            self.current = None;
        }
        if let Some((s, pid)) = &mut self.stream {
            let mut buf = [0u8; 128];
            if foreground() != Some(unsafe { libc::getpgid(*pid) }) {
                self.stream = None;
                self.current = None;
                return out;
            }
            match s.read(&mut buf) {
                Ok(n) if n != 0 => {
                    for b in &buf[..n] {
                        if let (Some(agent), Some(state)) =
                            (AGENTS.get((b >> 4) as usize), STATES.get((b & 15) as usize))
                        {
                            self.current = Some((*agent, *state));
                            out.push((*agent, *state));
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                _ => {
                    self.current = None;
                    self.stream = None;
                }
            }
        }
        out
    }
}
pub fn dispatch() -> Result<()> {
    match std::env::args_os()
        .nth(1)
        .and_then(|a| a.into_string().ok())
        .as_deref()
    {
        Some("--native-claude-hook") => {
            super::claude_hook();
            std::process::exit(0)
        }
        Some("--native-run") => std::process::exit(run()?),
        _ => Ok(()),
    }
}
fn run() -> Result<i32> {
    let mut args: Vec<_> = std::env::args_os().skip(2).collect();
    let name = args
        .first()
        .and_then(|s| s.to_str())
        .context("缺少 Agent")?;
    let kind = AGENTS
        .iter()
        .position(|a| a.as_str() == name)
        .context("未知 Agent")?;
    let agent = AGENTS[kind];
    let passthrough = || std::process::Command::new(name).args(&args[1..]).exec();
    let first = args.get(1).and_then(|a| a.to_str()).unwrap_or("");
    if !std::io::stdin().is_terminal()
        || !std::io::stdout().is_terminal()
        || args.iter().any(|a| {
            a.to_str().is_none()
                || matches!(
                    a.to_str(),
                    Some(
                        "--help"
                            | "-h"
                            | "--version"
                            | "-V"
                            | "--print"
                            | "-p"
                            | "--remote"
                            | "--settings"
                            | "--no-daemon"
                            | "--pure"
                    )
                )
        })
        || (agent == Agent::Codex
            && matches!(
                first,
                "exec"
                    | "e"
                    | "review"
                    | "login"
                    | "logout"
                    | "mcp"
                    | "mcp-server"
                    | "app-server"
                    | "app"
                    | "completion"
                    | "sandbox"
                    | "debug"
                    | "apply"
                    | "a"
                    | "cloud"
                    | "features"
                    | "help"
            ))
        || (agent == Agent::Claude
            && matches!(
                first,
                "auth"
                    | "mcp"
                    | "plugin"
                    | "install"
                    | "update"
                    | "doctor"
                    | "setup-token"
                    | "agents"
            ))
        || (agent == Agent::OpenCode
            && matches!(
                first,
                "run"
                    | "serve"
                    | "web"
                    | "attach"
                    | "acp"
                    | "update"
                    | "debug"
                    | "mcp"
                    | "models"
                    | "auth"
                    | "plugin"
            ))
        || unsafe { libc::tcgetpgrp(0) != libc::getpgrp() }
    {
        return Err(passthrough().into());
    }
    let socket = std::env::var("NLSH_NATIVE_ADDR")?;
    let Ok(mut stream) = UnixStream::connect_addr(&SocketAddr::from_abstract_name(socket)?) else {
        return Err(passthrough().into());
    };
    crate::peer::check_peer(&stream)?;
    stream.set_write_timeout(Some(Duration::from_millis(150)))?;
    let mut argv: Vec<String> = args.drain(..).map(|s| s.into_string().unwrap()).collect();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut env = Vec::new();
    let mut monitor = Monitor::prepare(
        agent,
        &mut argv,
        &mut env,
        &std::env::current_dir()?,
        &rt,
        Arc::new(|| {}),
        &[],
    )?
    .context("无法绑定 Agent")?;
    if agent == Agent::Pi {
        let plugin = monitor._dir.0.join("plugin.mjs");
        std::fs::write(&plugin, PI_PLUGIN)?;
        argv.splice(1..1, ["-e".into(), plugin.display().to_string()]);
    }
    let tag = (kind as u8) << 4;
    stream.write_all(&[tag])?;
    rt.block_on(async {
        let mut child = tokio::process::Command::new(&argv[0])
            .args(&argv[1..])
            .envs(env)
            .env_remove("NLSH_NATIVE_ADDR")
            .env_remove("NLSH_NATIVE_BIN")
            .kill_on_drop(true)
            .spawn()?;
        let mut open = true;
        loop {
            tokio::select! {
             // SIGINT is delivered to the whole foreground group, including the CLI.
             _=tokio::signal::ctrl_c()=>{},
             status=child.wait()=>{
               let status=status?;
               return Ok(status.code().unwrap_or(128+status.signal().unwrap_or(1)))
             }
             event=monitor.rx.recv(),if open=>{
               if event.is_none(){open=false;}
               let state=event.unwrap_or(State::Online);
               let n=STATES.iter().position(|s|*s==state).unwrap_or_default() as u8;
               let _=stream.write_all(&[tag|n]);
             }
            }
        }
    })
}
