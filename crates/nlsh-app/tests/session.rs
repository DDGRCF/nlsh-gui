//! 使用临时命名会话，绝不连接用户的默认会话。
use serde_json::{json, Value};
use std::{path::PathBuf, process::Command, thread, time::Duration};

struct Session(String);
impl Session {
    fn state_dir(&self) -> PathBuf {
        PathBuf::from("/tmp").join(format!("nlsh-test-{}", self.0))
    }
    fn agent(&self, mut request: Value) -> Value {
        // Shell 初始化会更新标题。仅在宿主明确拒绝旧版本且尚未执行时重新取状态。
        for _ in 0..8 {
            if request["op"] != "state" {
                request["revision"] = self.agent(json!({"op":"state"}))["revision"].clone();
            }
            let out = self
                .command()
                .args(["--agent", &request.to_string()])
                .output()
                .unwrap();
            let response: Value = serde_json::from_slice(&out.stdout).unwrap();
            if response["code"] == "stale" {
                thread::sleep(Duration::from_millis(60));
                continue;
            }
            assert!(
                out.status.success() && response["ok"] == true,
                "{request} {response}"
            );
            return response["state"].clone();
        }
        panic!("会话状态持续变化 {request}");
    }
    fn stop(&self) {
        self.run(&["--quit"]);
        for _ in 0..50 {
            thread::sleep(Duration::from_millis(100));
            if !self
                .command()
                .arg("--status")
                .output()
                .unwrap()
                .status
                .success()
            {
                return;
            }
        }
        panic!("会话未退出");
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_nlsh-gui"));
        cmd.args(["--session", &self.0])
            .env("XDG_STATE_HOME", self.state_dir());
        cmd
    }
    fn run(&self, args: &[&str]) -> String {
        let out = self.command().args(args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.command().arg("--quit").output();
        let _ = std::fs::remove_dir_all(self.state_dir());
    }
}

#[test]
#[ignore = "需要 Linux Wayland 或 X11 和可用的 GPU 渲染后端"]
fn detach_and_reattach() {
    let session = Session(format!("test-{}", uuid::Uuid::new_v4()));
    assert!(!session
        .command()
        .arg("--attach")
        .output()
        .unwrap()
        .status
        .success());
    let first = session.run(&["--no-model"]);
    assert!(first.contains("窗口已打开"));
    let pid = first.split_whitespace().nth(3).unwrap();
    let shell_pids =
        || std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap();
    let before = shell_pids();
    assert!(!before.trim().is_empty());
    for args in [&[][..], &["--attach"][..]] {
        let detached = session.run(&["--detach"]);
        assert!(detached.contains("后台运行"));
        assert_eq!(session.run(&["--status"]), detached);
        assert!(session.run(&["--list-sessions"]).contains(&detached));
        assert_eq!(session.run(args), first);
        assert_eq!(shell_pids(), before);
    }
    session.stop();
}

#[test]
#[ignore = "需要 Linux Wayland 或 X11 和可用的 GPU 渲染后端"]
fn restart_restores_session_view_and_named_project() {
    let session = Session(format!("记忆-{}", uuid::Uuid::new_v4()));
    session.run(&["--no-model"]);
    session.agent(json!({"op":"create", "project":"开发"}));
    session.agent(json!({"op":"apply","steps":[
        {"act":"UI","op":"split","dir":"right"},
        {"act":"UI","op":"zoom"}
    ]}));
    session.agent(json!({"op":"rename","pane":"cur","title":"日志"}));
    session.agent(json!({"op":"apply","steps":[
        {"act":"UI","op":"sidebar_off"},
        {"act":"UI","op":"mute"}
    ]}));
    session.stop();
    session.run(&["--no-model"]);
    let restored = session.agent(json!({"op":"state"}));
    assert_eq!(restored["sidebar"], false);
    assert_eq!(restored["notifications_muted"], true);
    assert_eq!(restored["project"], "开发");
    assert_eq!(restored["focused"], restored["zoomed"]);
    let panes = restored["panes"].as_array().unwrap();
    assert_eq!(panes.len(), 2);
    assert!(panes
        .iter()
        .any(|p| p["id"] == restored["focused"] && p["title"] == "日志"));
    session.stop();
    session.run(&["--no-model", "--cwd", "/tmp"]);
    let desktop = session.agent(json!({"op":"state"}));
    assert_eq!(desktop["project"], "桌面");
    assert_eq!(desktop["sidebar"], false);
    assert_eq!(desktop["panes"].as_array().unwrap().len(), 1);
    session.stop();
}
