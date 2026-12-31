use super::*;
use futures_util::{SinkExt, StreamExt};
use nlsh_telemetry::proc_bind::NativeThread;
use tokio_tungstenite::tungstenite::Message;

#[allow(clippy::too_many_arguments)]
pub(super) fn launch(
    rt: &tokio::runtime::Runtime,
    args: &mut Vec<String>,
    cwd: &Path,
    dir: Arc<Directory>,
    send: Sender,
    identity: NativeThread,
    sources: &[nlsh_telemetry::history::Reference],
    env: &[(String, String)],
) -> Result<JoinHandle<()>> {
    let socket = dir.0.join("server");
    let url = format!("unix://{}", socket.display());
    let mut cmd = tokio::process::Command::new(&args[0]);
    cmd.args(["app-server", "--listen", &url])
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir(cwd)
        .env_remove(nlsh_telemetry::history::ENV)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    if !sources.is_empty() {
        cmd.env(
            nlsh_telemetry::history::ENV,
            serde_json::to_string(sources)?,
        )
        .env("NLSH_GUI_BIN", std::env::current_exe()?);
    }
    if crate::terminal::pty::GUI_DRIVER_FILTER.load(std::sync::atomic::Ordering::Relaxed) {
        cmd.env_remove("VK_LOADER_DRIVERS_SELECT");
    }
    // Wait in the child, never in the renderer. Arguments stay literal even for handoff prompts.
    let ready = dir.0.join("ready");
    args.splice(1..1, ["--remote".into(), url]);
    const WAIT: &str = r#"
        n=0
        while [ ! -e "$0" ]; do
            n=$((n+1))
            if [ "$n" -ge 500 ]; then echo 'Codex app-server 启动超时' >&2; exit 1; fi
            sleep 0.02
        done
        exec "$@"
    "#;
    args.splice(
        0..0,
        [
            "/bin/sh".into(),
            "-c".into(),
            WAIT.into(),
            ready.display().to_string(),
        ],
    );
    Ok(rt.spawn(async move {
        let _keep = dir;
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => {
                tracing::warn!("启动 Codex app-server 失败 {e}");
                return;
            }
        };
        let mut current = String::new();
        loop {
            tokio::select! {
                _ = child.wait() => break,
                result = observe(&socket,&ready,&send,&identity,&mut current) => {
                    if let Err(e) = result { tracing::warn!("Codex 状态连接中断 {e}"); }
                }
            }
            // Losing the observer must never terminate an ongoing user turn.
            send.emit(State::Online).await;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        identity.update(None);
        send.emit(State::Online).await;
    }))
}
fn status(s: &Value) -> State {
    match s["type"].as_str() {
        Some("idle") => State::Idle,
        Some("systemError") => State::Error,
        Some("active") => {
            let flags = s["activeFlags"].as_array().map_or(&[][..], Vec::as_slice);
            if flags.iter().any(|f| f == "waitingOnApproval") {
                State::WaitingConfirm
            } else if flags.iter().any(|f| f == "waitingOnUserInput") {
                State::WaitingInput
            } else {
                State::Running
            }
        }
        _ => State::Online,
    }
}
async fn observe(
    socket: &Path,
    ready: &Path,
    send: &Sender,
    identity: &NativeThread,
    current: &mut String,
) -> Result<()> {
    let stream = loop {
        if let Ok(s) = tokio::net::UnixStream::connect(socket).await {
            break s;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let (mut ws, _) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::client_async("ws://localhost/", stream),
    )
    .await??;
    let req = json!({"method":"initialize","id":1,"params":{"clientInfo":{"name":"nlsh_gui","title":"nlsh-gui","version":env!("CARGO_PKG_VERSION")}}});
    ws.send(Message::text(req.to_string())).await?;
    let mut initialized = false;
    let mut awaiting_snapshot = false;
    let mut ping_sent = false;
    loop {
        let timeout = if !initialized || awaiting_snapshot {
            5
        } else if ping_sent {
            10
        } else {
            30
        };
        let msg = match tokio::time::timeout(Duration::from_secs(timeout), ws.next()).await {
            Ok(Some(msg)) => msg,
            Ok(None) => break,
            Err(_) if initialized && !awaiting_snapshot && !ping_sent => {
                ws.send(Message::Ping(Default::default())).await?;
                ping_sent = true;
                continue;
            }
            Err(_) => anyhow::bail!("Codex 状态响应超时"),
        };
        ping_sent = false;
        let Message::Text(text) = msg? else { continue };
        let event: Value = serde_json::from_str(&text)?;
        if !initialized {
            if event["id"] != 1 {
                continue;
            }
            anyhow::ensure!(event["result"].is_object(), "Codex 初始化失败");
            initialized = true;
            ws.send(Message::text(r#"{"method":"initialized"}"#))
                .await?;
            tokio::fs::write(ready, b"").await?;
            if !current.is_empty() {
                awaiting_snapshot = true;
                let read = json!({"method":"thread/read","id":2,"params":{"threadId":*current,"includeTurns":false}});
                ws.send(Message::text(read.to_string())).await?;
            }
            continue;
        }
        if event["id"] == 2 && awaiting_snapshot {
            awaiting_snapshot = false;
            if event["result"]["thread"]["id"] != current.as_str() {
                continue;
            }
            send.emit(status(&event["result"]["thread"]["status"]))
                .await;
            continue;
        }
        let p = &event["params"];
        match event["method"].as_str() {
            Some("thread/started") => {
                let t = &p["thread"];
                if t["source"].get("subAgent").is_some() || !t["parentThreadId"].is_null() {
                    continue;
                }
                let Some(id) = t["id"].as_str() else { continue };
                if uuid::Uuid::parse_str(id).is_err() {
                    continue;
                }
                if !current.is_empty() && current != id {
                    send.emit(State::Online).await;
                }
                awaiting_snapshot = false;
                *current = id.into();
                identity.update(Some((
                    current.clone(),
                    t["path"].as_str().map(PathBuf::from),
                )));
                send.emit(status(&t["status"])).await;
            }
            Some("thread/status/changed")
                if p["threadId"] == current.as_str() && !current.is_empty() =>
            {
                awaiting_snapshot = false;
                send.emit(status(&p["status"])).await
            }
            Some("thread/closed") if p["threadId"] == current.as_str() => {
                awaiting_snapshot = false;
                current.clear();
                identity.update(None);
                send.emit(State::Online).await;
            }
            _ => {}
        }
    }
    Ok(())
}
#[test]
fn active_flags() {
    assert_eq!(
        status(&json!({"type":"active","activeFlags":["waitingOnApproval"]})),
        State::WaitingConfirm
    );
    assert_eq!(
        status(&json!({"type":"active","activeFlags":["waitingOnUserInput"]})),
        State::WaitingInput
    );
    assert_eq!(status(&json!({"type":"notLoaded"})), State::Online);
}
