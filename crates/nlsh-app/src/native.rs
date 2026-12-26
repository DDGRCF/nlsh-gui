//! Local lifecycle events only. The terminal byte stream cannot report Agent state.
use anyhow::{Context, Result};
use nlsh_core::{AgentActivity as State, AgentKind as Agent};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{io::AsyncReadExt, net::UnixListener, sync::mpsc, task::JoinHandle};
mod codex;
pub mod manual;
pub const PI_PLUGIN: &str = concat!(
    include_str!("../../../integrations/activity.mjs"),
    "\n",
    include_str!("../../../integrations/pi/session-read.mjs"),
    "\n",
    include_str!("../../../integrations/pi/pi-session.mjs")
);

struct Directory(PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        for name in ["events", "server", "ready", "plugin.mjs", "activity.mjs"] {
            let _ = std::fs::remove_file(self.0.join(name));
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}
struct Sender {
    tx: mpsc::Sender<State>,
    wake: Arc<dyn Fn() + Send + Sync>,
}
impl Sender {
    async fn emit(&self, state: State) {
        if self.tx.send(state).await.is_ok() {
            (self.wake)();
        }
    }
}
pub struct Monitor {
    rx: mpsc::Receiver<State>,
    task: JoinHandle<()>,
    _dir: Arc<Directory>,
    pub thread: Option<nlsh_telemetry::proc_bind::NativeThread>,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Monitor {
    pub fn next(&mut self) -> Option<State> {
        self.rx.try_recv().ok()
    }
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        agent: Agent,
        args: &mut Vec<String>,
        env: &mut Vec<(String, String)>,
        cwd: &Path,
        rt: &tokio::runtime::Runtime,
        wake: Arc<dyn Fn() + Send + Sync>,
        sources: &[nlsh_telemetry::history::Reference],
    ) -> Result<Option<Self>> {
        let Some(bin) = args
            .first()
            .and_then(|s| Path::new(s).file_name())
            .and_then(|s| s.to_str())
        else {
            return Ok(None);
        };
        if !matches!(
            (agent, bin),
            (Agent::Codex, "codex")
                | (Agent::Claude, "claude")
                | (Agent::Pi, "pi")
                | (Agent::OpenCode, "opencode")
        ) {
            return Ok(None);
        }
        // Resolve the same program for the PTY and its background server. A
        // project can itself contain a directory named "claude" or "codex".
        if !Path::new(&args[0]).is_absolute() {
            use std::os::unix::fs::PermissionsExt;
            let path = std::env::var_os("PATH").unwrap_or_default();
            let exe = std::env::split_paths(&path)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(bin))
                .find(|p| {
                    p.metadata()
                        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                })
                .context("找不到 Agent 程序")?;
            args[0] = exe.to_str().context("程序路径无效")?.into();
        }
        let path = PathBuf::from(format!("/tmp/nlsh-events-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        let dir = Arc::new(Directory(path.clone()));
        let (tx, rx) = mpsc::channel(128);
        let send = Sender { tx, wake };
        let mut thread = None;
        let task = if agent == Agent::Codex {
            let identity = nlsh_telemetry::proc_bind::NativeThread::default();
            thread = Some(identity.clone());
            codex::launch(rt, args, cwd, dir.clone(), send, identity, sources)?
        } else {
            let socket = path.join("events");
            let listener = std::os::unix::net::UnixListener::bind(&socket)?;
            listener.set_nonblocking(true)?;
            env.push(("NLSH_ACTIVITY".into(), socket.display().to_string()));
            if agent == Agent::Claude {
                let hook = format!(
                    "{} --native-claude-hook",
                    nlsh_policy::shell_quote(
                        std::env::current_exe()?.to_str().context("程序路径无效")?
                    )
                );
                let mut hooks = json!({});
                for name in [
                    "SessionStart",
                    "UserPromptSubmit",
                    "PreToolUse",
                    "PostToolUse",
                    "PostToolUseFailure",
                    "PermissionRequest",
                    "PermissionDenied",
                    "Stop",
                    "StopFailure",
                    "Interrupt",
                    "SessionEnd",
                ] {
                    hooks[name] =
                        json!([{"hooks":[{"type":"command","command":hook,"timeout":3}]}]);
                }
                args.splice(
                    1..1,
                    ["--settings".into(), json!({"hooks":hooks}).to_string()],
                );
            }
            if agent == Agent::OpenCode {
                std::fs::write(
                    path.join("activity.mjs"),
                    include_str!("../../../integrations/activity.mjs"),
                )?;
                let file = path.join("plugin.mjs");
                std::fs::write(&file, include_str!("../../../integrations/opencode.mjs"))?;
                let mut config = match std::env::var("OPENCODE_CONFIG_CONTENT") {
                    Ok(s) if !s.trim().is_empty() => {
                        serde_json::from_str(&s).context("无法合并 OpenCode 配置")?
                    }
                    _ => json!({}),
                };
                let plugins = config
                    .as_object_mut()
                    .context("OpenCode 配置无效")?
                    .entry("plugin")
                    .or_insert(json!([]));
                plugins
                    .as_array_mut()
                    .context("OpenCode 插件配置无效")?
                    .push(json!(format!("file://{}", file.display())));
                env.push(("OPENCODE_CONFIG_CONTENT".into(), config.to_string()));
            }
            rt.spawn(async move {
                if let Ok(listener) = UnixListener::from_std(listener) {
                    listen(listener, agent, &send).await;
                }
                send.emit(State::Online).await;
            })
        };
        Ok(Some(Self {
            rx,
            task,
            _dir: dir,
            thread,
        }))
    }
}

#[derive(serde::Deserialize, serde::Serialize, Default)]
#[serde(default)]
struct Hook {
    hook_event_name: String,
    session_id: String,
    agent_id: Option<String>,
    tool_use_id: String,
    tool_name: String,
}
// Never forward tool arguments, prompts, or transcript contents to the GUI.
pub fn claude_hook() {
    let Some(socket) = std::env::var_os("NLSH_ACTIVITY") else {
        return;
    };
    let Ok(event) = serde_json::from_reader::<_, Hook>(std::io::stdin().lock().take(16 << 20))
    else {
        return;
    };
    if event.agent_id.is_some() || event.session_id.is_empty() {
        return;
    }
    if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
        if let Ok(bytes) = serde_json::to_vec(&event) {
            let _ = stream.write_all(&bytes);
        }
    }
}

#[derive(Default)]
struct Claude {
    session: String,
    tools: HashMap<String, State>,
}
impl Claude {
    fn event(&mut self, h: Hook) -> Option<State> {
        if h.agent_id.is_some() || h.session_id.is_empty() {
            return None;
        }
        if h.hook_event_name == "SessionStart" || self.session.is_empty() {
            self.session = h.session_id.clone();
            self.tools.clear();
        }
        if self.session != h.session_id {
            return None;
        }
        let state = match h.hook_event_name.as_str() {
            "SessionStart" | "Stop" => State::Idle,
            "Interrupt" | "SessionEnd" => State::Online,
            "StopFailure" => State::Error,
            "UserPromptSubmit" => State::Running,
            "PreToolUse" | "PermissionRequest" | "PostToolUse" | "PostToolUseFailure"
            | "PermissionDenied" => {
                match h.hook_event_name.as_str() {
                    "PermissionRequest" => {
                        self.tools.insert(h.tool_use_id, State::WaitingConfirm);
                    }
                    "PreToolUse" => {
                        self.tools.insert(
                            h.tool_use_id,
                            if h.tool_name == "AskUserQuestion" {
                                State::WaitingInput
                            } else {
                                State::ToolRunning
                            },
                        );
                    }
                    _ => {
                        self.tools.remove(&h.tool_use_id);
                    }
                }
                return Some(
                    [
                        State::WaitingConfirm,
                        State::WaitingInput,
                        State::ToolRunning,
                    ]
                    .into_iter()
                    .find(|s| self.tools.values().any(|v| v == s))
                    .unwrap_or(State::Running),
                );
            }
            _ => return None,
        };
        self.tools.clear();
        Some(state)
    }
}
async fn listen(listener: UnixListener, agent: Agent, send: &Sender) {
    let mut claude = Claude::default();
    while let Ok((mut stream, _)) = listener.accept().await {
        if agent == Agent::Claude {
            let mut data = Vec::new();
            if let Ok(Ok(_)) = tokio::time::timeout(
                Duration::from_secs(1),
                stream.take(4096).read_to_end(&mut data),
            )
            .await
            {
                let Ok(h) = serde_json::from_slice::<Hook>(&data) else {
                    continue;
                };
                let switched = h.hook_event_name == "SessionStart"
                    && h.agent_id.is_none()
                    && !h.session_id.is_empty()
                    && h.session_id != claude.session;
                if let Some(state) = claude.event(h) {
                    if switched {
                        send.emit(State::Online).await;
                    }
                    send.emit(state).await;
                }
            }
        } else {
            while let Ok(b) = stream.read_u8().await {
                let state = match b {
                    b'i' => State::Idle,
                    b'r' => State::Running,
                    b't' => State::ToolRunning,
                    b'h' => State::Thinking,
                    b'c' => State::WaitingConfirm,
                    b'q' => State::WaitingInput,
                    b'e' => State::Error,
                    _ => State::Online,
                };
                send.emit(state).await;
            }
            send.emit(State::Online).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn claude_parallel_calls_and_session_switch() {
        let mut c = Claude::default();
        let hook = |name: &str, id: &str| Hook {
            hook_event_name: name.into(),
            tool_use_id: id.into(),
            session_id: "one".into(),
            ..Default::default()
        };
        assert_eq!(c.event(hook("SessionStart", "")), Some(State::Idle));
        assert_eq!(c.event(hook("UserPromptSubmit", "")), Some(State::Running));
        assert_eq!(c.event(hook("PreToolUse", "a")), Some(State::ToolRunning));
        assert_eq!(
            c.event(hook("PermissionRequest", "a")),
            Some(State::WaitingConfirm)
        );
        assert_eq!(
            c.event(hook("PreToolUse", "b")),
            Some(State::WaitingConfirm)
        );
        assert_eq!(
            c.event(hook("PostToolUse", "b")),
            Some(State::WaitingConfirm)
        );
        assert_eq!(c.event(hook("PostToolUse", "a")), Some(State::Running));
        assert_eq!(
            c.event(Hook {
                agent_id: Some("child".into()),
                ..hook("Stop", "")
            }),
            None
        );
        assert_eq!(
            c.event(Hook {
                tool_name: "AskUserQuestion".into(),
                ..hook("PreToolUse", "c")
            }),
            Some(State::WaitingInput)
        );
        assert_eq!(c.event(hook("StopFailure", "")), Some(State::Error));
        assert_eq!(
            c.event(Hook {
                session_id: "two".into(),
                ..hook("SessionStart", "")
            }),
            Some(State::Idle)
        );
        assert_eq!(c.event(hook("Stop", "")), None);
    }
    #[tokio::test]
    async fn channel_disconnect_never_signals_idle() {
        let path = PathBuf::from(format!("/tmp/nlsh-test-{}", uuid::Uuid::new_v4()));
        let listener = UnixListener::bind(&path).unwrap();
        let (tx, mut rx) = mpsc::channel(8);
        let send = Sender {
            tx,
            wake: Arc::new(|| {}),
        };
        let task = tokio::spawn(async move { listen(listener, Agent::Pi, &send).await });
        let mut stream = tokio::net::UnixStream::connect(&path).await.unwrap();
        std::fs::remove_file(path).unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut stream, b"irtq")
            .await
            .unwrap();
        drop(stream);
        for expected in [
            State::Idle,
            State::Running,
            State::ToolRunning,
            State::WaitingInput,
            State::Online,
        ] {
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(2), rx.recv())
                    .await
                    .unwrap(),
                Some(expected)
            );
        }
        task.abort();
    }
}
