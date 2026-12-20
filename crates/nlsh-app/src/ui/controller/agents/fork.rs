use crate::ui::controller::*;
use anyhow::{bail, ensure, Context};
use nlsh_telemetry::AgentProcessBinding;
use std::os::unix::fs::OpenOptionsExt;

pub(in crate::ui::controller) struct PiExtension(pub(in crate::ui::controller) PathBuf);
impl PiExtension {
    pub(in crate::ui::controller) fn create() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("nlsh-pi-{}.mjs", uuid::Uuid::new_v4()));
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)?;
        let ext = Self(path);
        file.write_all(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../integrations/pi/session-read.mjs")))?;
        file.write_all(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../integrations/pi/pi-session.mjs")))?;
        Ok(ext)
    }
}
impl Drop for PiExtension {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn fork_command(b: &AgentProcessBinding) -> Result<String> {
    let Some(agent) = b.agent else {
        return Ok(String::new());
    };
    ensure!(
        matches!(agent, AgentKind::Codex | AgentKind::Claude | AgentKind::Pi),
        "该 Agent 暂不支持会话分叉"
    );
    let path = b
        .transcript_path
        .as_deref()
        .context("未能确认当前会话，请在保存对话后重试")?;
    let id = &b.session_id;
    ensure!(path.is_file() && !id.is_empty(), "会话尚未保存");
    if agent == AgentKind::Pi {
        let path = path.to_str().context("会话路径编码无效")?;
        ensure!(
            !path.chars().any(char::is_control) && path.starts_with('/'),
            "会话路径无效"
        );
        let bin = if path.contains("/.omp/") { "omp" } else { "pi" };
        return Ok(format!("{bin} --fork {}", shell_quote(path)));
    }
    let id = uuid::Uuid::parse_str(id).context("当前会话编号无效")?;
    Ok(match agent {
        AgentKind::Claude => format!("claude --resume {id} --fork-session"),
        AgentKind::Codex => format!("codex fork {id}"),
        _ => unreachable!(),
    })
}
impl CockpitApp {
    pub(in crate::ui::controller) fn with_pi_binding(&mut self, cmd: String) -> String {
        if cmd != "pi" && !cmd.starts_with("pi --fork ") {
            return cmd;
        }
        if self.pi_extension.is_none() {
            self.pi_extension = PiExtension::create().ok();
        }
        match &self.pi_extension {
            Some(ext) => format!("{cmd} -e {}", shell_quote(&ext.0.to_string_lossy())),
            None => cmd,
        }
    }
    pub(in crate::ui::controller) fn fork_selected(&mut self, id: PaneId) {
        if let Err(e) = self.fork_pane(id) {
            self.show_toast(&e.to_string(), 0xDB6D28);
        }
    }
    pub(in crate::ui::controller) fn fork_pane(&mut self, id: PaneId) -> Result<PaneId> {
        ensure!(self.layout.all_panes().contains(&id), "面板不在当前工程");
        ensure!(self.layout.pane_count() < 32, "工程面板已满");
        let rec = self.registry.get(id).context("面板已关闭")?;
        let pid = rec.pid.context("无法确认终端进程")?;
        let b = nlsh_telemetry::resolve_pane_binding(pid, &rec.cwd, &nlsh_core::config::home_dir());
        if b.agent.is_none() && rec.agent.is_agent() {
            bail!("无法确认此 Agent 的会话")
        }
        let cwd = PathBuf::from(b.live_cwd.as_deref().context("无法读取工作目录")?);
        let cmd = self.with_pi_binding(fork_command(&b)?);
        let new = self.spawn_pane_with(
            SpawnLayout::Split,
            Some(Dir::Right),
            None,
            Some(id),
            b.agent.unwrap_or_default(),
            &cwd,
            &cmd,
        )?;
        self.ui.picker = None;
        self.activate_terminal();
        self.registry.get_mut(new).unwrap().l1_title = format!("来自 {id} 的分支");
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forks_require_an_explicit_session() {
        let mut binding = AgentProcessBinding {
            agent: Some(AgentKind::Codex),
            ..Default::default()
        };
        assert!(fork_command(&binding).is_err());
        binding.transcript_path = Some(std::env::current_exe().unwrap());
        binding.session_id = "--last".into();
        assert!(fork_command(&binding).is_err());
        binding.session_id = uuid::Uuid::new_v4().to_string();
        assert_eq!(
            fork_command(&binding).unwrap(),
            format!("codex fork {}", binding.session_id)
        );
        binding.agent = Some(AgentKind::Claude);
        assert_eq!(
            fork_command(&binding).unwrap(),
            format!("claude --resume {} --fork-session", binding.session_id)
        );
    }
}
