use crate::types::{AgentKind, Dir, PaneId, Region, SpawnLayout, SpawnMode, Step, UiOp};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

pub const GBNF_GRAMMAR: &str = include_str!("../../../config/semantic.gbnf");
pub const SYSTEM_PROMPT: &str = include_str!("../../../config/semantic-prompt.txt");
pub const CORE_TOOLS: &[(&str, &str)] = &[];
pub fn system_prompt_full() -> String {
    let names = AgentKind::all_agents()
        .iter()
        .map(|a| a.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    SYSTEM_PROMPT.trim_end().replace(
        "HANDOFF_TARGETS: claude codex agy pi opencode",
        &format!("HANDOFF_TARGETS: {names}"),
    )
}

pub fn panel_grammar() -> &'static str {
    GBNF_GRAMMAR
}

pub const SUMMARIZE_SYSTEM_PROMPT: &str =
    "根据终端最近输出，总结为6-12个字的中文短标题（不带引号、标点和换行）。";

pub const SUMMARIZE_GBNF: &str = r#"
root ::= char+
char ::= [^"\n\r\\`<>'{}\[\]:]
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneState { Confirm, Question, Thinking, Tool, Error, Idle }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clarification { MultipleTargets }

/// 前台推理输出（经 GBNF 强约束反序列化）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "UPPERCASE")]
pub enum ModelIntent {
    Handoff { pane: String, agent: String },
    Ensure { agent: AgentKind },
    Select {
        state: PaneState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<AgentKind>,
        op: UiOp,
    },
    Clarify { reason: Clarification },
    Exec {
        pane: String,
        cmd: String,
    },
    Spawn {
        layout: SpawnLayout,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dir: Option<Dir>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<Region>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        agent: AgentKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<SpawnMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<String>,
    },
    Ui {
        pane: String,
        op: UiOp,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<Region>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dir: Option<Dir>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<Step>,
    },
    Seq {
        steps: Vec<ModelIntent>,
    },
    Abort {
        pane: String,
    },
    Ignore,
}

fn valid_pane_ref(p: &str) -> bool {
    p == "cur" || PaneId::parse(p).is_some()
}

impl ModelIntent {
    pub fn parse(text: &str) -> Result<Self> {
        let start = text
            .find('{')
            .ok_or_else(|| anyhow::anyhow!("模型输出无 JSON 对象"))?;
        let end = text
            .rfind('}')
            .ok_or_else(|| anyhow::anyhow!("模型输出 JSON 未闭合"))?;
        if end <= start {
            bail!("模型输出 JSON 范围无效");
        }
        let intent: ModelIntent = serde_json::from_str(&text[start..=end])?;
        intent.validate()?;
        Ok(intent)
    }

    pub fn validate(&self) -> Result<()> {
        match self {
            ModelIntent::Handoff { pane, agent } => {
                if !valid_pane_ref(pane) || !crate::agents::valid_id(agent) {bail!("无效交接目标")}
            }
            ModelIntent::Ensure { agent } if !agent.is_agent() => bail!("ENSURE 仅支持助手"),
            ModelIntent::Select { op, agent, .. }
                if !matches!(op, UiOp::Focus | UiOp::Zoom | UiOp::Show)
                    || *agent == Some(AgentKind::Shell) => bail!("无效的状态选择"),
            ModelIntent::Ensure { .. } | ModelIntent::Select { .. } | ModelIntent::Clarify { .. } => {}
            ModelIntent::Exec { pane, cmd } => {
                if !valid_pane_ref(pane) {
                    bail!("无效 pane 引用: {pane}");
                }
                if cmd.trim().is_empty() {
                    bail!("EXEC 缺少 cmd");
                }
            }
            ModelIntent::Spawn {
                layout,
                dir,
                region,
                target,
                agent,
                task,
                ..
            } => {
                if let Some(t) = target {
                    if !valid_pane_ref(t) {
                        bail!("SPAWN 无效 target: {t}");
                    }
                }
                if let Some(tsk) = task {
                    if tsk.trim().is_empty() {
                        bail!("SPAWN task 为空");
                    }
                }
                if *layout == SpawnLayout::Current {
                    if dir.is_some() || region.is_some() {
                        bail!("SPAWN current 不允许指定 dir 或 region");
                    }
                    if *agent == AgentKind::Shell {
                        bail!("SPAWN current 不允许 agent=shell");
                    }
                }
            }
            ModelIntent::Ui {
                pane,
                op,
                target,
                region,
                dir,
                step,
            } => {
                if !valid_pane_ref(pane) {
                    bail!("UI 无效 pane 引用: {pane}");
                }
                if let Some(t) = target {
                    if !valid_pane_ref(t) {
                        bail!("UI 无效 target 引用: {t}");
                    }
                }
                match op {
                    UiOp::Float | UiOp::Tile | UiOp::Hide | UiOp::Show | UiOp::Rows | UiOp::Columns | UiOp::Grid | UiOp::MainStack | UiOp::Spiral | UiOp::SidebarOn | UiOp::SidebarOff | UiOp::Files | UiOp::Git | UiOp::Notices | UiOp::Mute | UiOp::Unmute | UiOp::ReadAll | UiOp::Picker | UiOp::Focus | UiOp::Zoom | UiOp::Unzoom | UiOp::Close => {}
                    UiOp::Split => {
                        if dir.is_none() {
                            bail!("UI split 缺少 dir");
                        }
                    }
                    UiOp::Resize => {
                        if dir.is_none() || step.is_none() {
                            bail!("UI resize 缺少 dir 或 step");
                        }
                    }
                    UiOp::Dock => {
                        if region.is_none() {
                            bail!("UI dock 缺少 region");
                        }
                    }
                    UiOp::Stack => {
                        if region.is_none() && target.is_none() {
                            bail!("UI stack 需要 region 或 target");
                        }
                    }
                    UiOp::Swap => {
                        if target.is_none() {
                            bail!("UI swap 缺少 target");
                        }
                    }
                }
            }
            ModelIntent::Seq { steps } => {
                if !(2..=8).contains(&steps.len()) {
                    bail!("SEQ steps 数量必须为 2 到 8，实际: {}", steps.len());
                }
                let last_idx = steps.len() - 1;
                for s in &steps[..last_idx] {
                    match s {
                        ModelIntent::Ui { op: UiOp::Close, .. } => bail!("关闭必须是最后一步"),
                        ModelIntent::Ui { .. } | ModelIntent::Spawn {
                            layout: SpawnLayout::Split | SpawnLayout::Stack,
                            task: None, cwd: None, mode: None, ..
                        } => s.validate()?,
                        _ => bail!("SEQ 前置步骤只允许界面操作和新开面板"),
                    }
                }
                match &steps[last_idx] {
                    ModelIntent::Spawn {
                        agent: AgentKind::Shell,
                        task: Some(_),
                        ..
                    } => bail!("组合中的 Shell 命令必须通过分屏后的 EXEC 确认"),
                    s @ (ModelIntent::Spawn { .. } | ModelIntent::Ui { .. }) => s.validate()?,
                    ModelIntent::Exec { pane, .. }
                        if pane == "cur"
                            && matches!(
                                steps[last_idx - 1],
                                ModelIntent::Ui {
                                    op: UiOp::Split,
                                    ..
                                }
                            )
                            && (last_idx == 1
                                || matches!(
                                    steps[0],
                                    ModelIntent::Ui {
                                        op: UiOp::Focus,
                                        ..
                                    }
                                )) =>
                    {
                        steps[last_idx].validate()?
                    }
                    _ => bail!("SEQ 仅允许 UI、SPAWN 或分屏后在新终端执行命令"),
                }
            }
            ModelIntent::Abort { pane } => {
                if !valid_pane_ref(pane) {
                    bail!("ABORT 无效 pane 引用: {pane}");
                }
            }
            ModelIntent::Ignore => {}
        }
        Ok(())
    }
}

/// 后处理层输出（驱动执行器与内联 UI 反馈条）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchOutcome {
    Executed {
        pane: String,
        cmd: String,
        note: Option<String>,
    },
    Spawned {
        new_pane: String,
        agent: AgentKind,
        launch_cmd: String,
    },
    UiApplied {
        summary: String,
    },
    PendingConfirm {
        pane: String,
        preview: String,
        risk: String,
    },
    BusyPaneWarning {
        pane: String,
        running_proc: String,
        cmd: String,
    },
    Blocked {
        reason: String,
    },
    PendingFix {
        original: String,
        candidates: Vec<String>,
        reason: String,
    },
    Ignored {
        reason: String,
    },
}

const TUI_PROGRAMS: &[&str] = &[
    "nvim",
    "vim",
    "vi",
    "nano",
    "emacs",
    "top",
    "htop",
    "btop",
    "less",
    "more",
    "man",
    "fzf",
    "ssh",
    "python3",
    "python",
    "bash",
    "sh",
    "zsh",
    "gdb",
    "sqlite3",
    "node",
    "ranger",
    "lazygit",
    "tig",
    "watch",
    "ipython",
    "claude",
    "codex",
    "agy",
    "antigravity",
    "pi",
    "omp",
    "opencode",
    "gemini",
    "cursor-agent",
    "copilot",
    "crush",
];

fn agent_batch_flags(base: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    match base {
        "claude" => Some((&["-p", "--print"], &[])),
        "codex" => Some((&[], &["exec", "e", "review"])),
        "agy" | "antigravity" => Some((&["-p", "--print", "--prompt"], &["usage"])),
        "pi" | "omp" => Some((&["-p", "--print"], &["usage", "list"])),
        "opencode" => Some((&[], &["run", "stats", "models", "session"])),
        "gemini" => Some((&["-p", "--prompt"], &[])),
        "cursor-agent" => Some((&["-p", "--print"], &[])),
        "copilot" => Some((&["-p", "--prompt"], &[])),
        "crush" => Some((&[], &["run"])),
        _ => None,
    }
}

pub fn is_agent_batch(cmd: &str) -> bool {
    let Some(argv) = shlex::split(cmd) else {
        return false;
    };
    let mut it = argv
        .iter()
        .skip_while(|a| a.contains('=') && !a.starts_with('-'));
    let Some(first) = it.next() else {
        return false;
    };
    let first = if first == "sudo" || first == "env" {
        it.next().unwrap_or(first)
    } else {
        first
    };
    let base = std::path::Path::new(first)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| first.clone());
    let Some((flags, subs)) = agent_batch_flags(&base) else {
        return false;
    };
    let rest: Vec<&String> = it.collect();
    if let Some(sub) = rest.first() {
        if subs.iter().any(|s| s == &sub.as_str()) {
            return true;
        }
    }
    rest.iter().any(|a| flags.iter().any(|f| f == &a.as_str()))
}

pub fn is_tui(cmd: &str) -> bool {
    let Some(argv) = shlex::split(cmd) else {
        return false;
    };
    let Some(first) = argv.first() else {
        return false;
    };
    let prog = if first == "sudo" || first == "env" {
        argv.iter()
            .skip(1)
            .find(|a| !a.contains('=') && !a.starts_with('-'))
    } else {
        Some(first)
    };
    match prog {
        Some(p) => {
            let base = std::path::Path::new(p)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.clone());
            if agent_batch_flags(&base).is_some() && is_agent_batch(cmd) {
                return false;
            }
            TUI_PROGRAMS.contains(&base.as_str())
        }
        None => false,
    }
}

pub fn clean_cmd(cmd: &str) -> String {
    let t = cmd.trim();
    let t = t.strip_prefix("$ ").unwrap_or(t);
    let one_line = t.trim().replace('\n', "; ");
    if one_line.starts_with("awk ") || one_line.starts_with("awk'") {
        let mut s = one_line;
        for _ in 0..3 {
            let n = s.replace("{{", "{").replace("}}", "}");
            if n == s {
                break;
            }
            s = n;
        }
        s
    } else {
        one_line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_exec_with_quotes_and_escapes() {
        let raw = r#"{"act":"EXEC","pane":"cur","cmd":"git commit -m \"fix login\" && rg \"foo\\\\bar\""}"#;
        let intent = ModelIntent::parse(raw).unwrap();
        match intent {
            ModelIntent::Exec { pane, cmd } => {
                assert_eq!(pane, "cur");
                assert!(cmd.contains("\"fix login\""));
            }
            _ => panic!("expected Exec"),
        }
    }

    #[test]
    fn parse_spawn_with_agent_and_raw() {
        let raw = r#"{"act":"SPAWN","layout":"stack","region":"bottom_left","agent":"codex","cwd":"../stcmd","mode":"interactive","task":"{{RAW}}"}"#;
        let intent = ModelIntent::parse(raw).unwrap();
        match intent {
            ModelIntent::Spawn {
                layout,
                region,
                agent,
                cwd,
                mode,
                task,
                ..
            } => {
                assert_eq!(layout, SpawnLayout::Stack);
                assert_eq!(region, Some(Region::BottomLeft));
                assert_eq!(agent, AgentKind::Codex);
                assert_eq!(cwd.as_deref(), Some("../stcmd"));
                assert_eq!(mode, Some(SpawnMode::Interactive));
                assert_eq!(task.as_deref(), Some("{{RAW}}"));
            }
            _ => panic!("expected Spawn"),
        }
    }

    #[test]
    fn parse_ui_and_reject_invalid_missing_fields() {
        let ok =
            ModelIntent::parse(r#"{"act":"UI","pane":"p2","op":"swap","target":"p3"}"#).unwrap();
        assert!(matches!(ok, ModelIntent::Ui { op: UiOp::Swap, .. }));
        assert!(ModelIntent::parse(r#"{"act":"UI","pane":"p2","op":"swap"}"#).is_err());
        assert!(ModelIntent::parse(r#"{"act":"UI","pane":"p2","op":"resize","dir":"h"}"#).is_err());
        assert!(ModelIntent::parse(r#"{"act":"EXEC","pane":"cur","cmd":"   "}"#).is_err());
        assert!(ModelIntent::parse(r#"{"act":"ABORT","pane":"p1"}"#).is_ok());
        assert!(ModelIntent::parse(r#"{"act":"IGNORE"}"#).is_ok());
    }

    #[test]
    fn tui_and_batch_detection() {
        assert!(is_tui("claude"));
        assert!(is_tui("agy -i 'fix bug'"));
        assert!(is_tui("opencode --prompt 'hello'"));
        assert!(!is_tui("claude -p 'hello'"));
        assert!(!is_tui("codex exec 'hello'"));
        assert!(!is_tui("opencode run 'hello'"));
        assert!(!is_tui("agy usage --json"));
    }

    #[test]
    fn clean_cmd_strips_prompt_and_awk_braces() {
        assert_eq!(clean_cmd("$ ls\npwd"), "ls; pwd");
        assert_eq!(
            clean_cmd("awk 'END{{print NR}}}' a.txt"),
            "awk 'END{print NR}' a.txt"
        );
    }

    #[test]
    fn parse_spawn_current_and_seq_validation() {
        let cur = ModelIntent::parse(
            r#"{"act":"SPAWN","layout":"current","agent":"claude","mode":"interactive","task":"{{RAW}}"}"#,
        )
        .unwrap();
        assert!(matches!(
            cur,
            ModelIntent::Spawn {
                layout: SpawnLayout::Current,
                agent: AgentKind::Claude,
                ..
            }
        ));
        assert!(ModelIntent::parse(
            r#"{"act":"SPAWN","layout":"current","dir":"right","agent":"claude"}"#,
        )
        .is_err());
        assert!(ModelIntent::parse(
            r#"{"act":"SPAWN","layout":"current","region":"left","agent":"codex"}"#,
        )
        .is_err());
        assert!(
            ModelIntent::parse(r#"{"act":"SPAWN","layout":"current","agent":"shell"}"#,).is_err()
        );

        let mixed = r#"{"act":"SEQ","steps":[{"act":"UI","pane":"p1","op":"split","dir":"right"},{"act":"EXEC","pane":"cur","cmd":"pwd"}]}"#;
        assert!(ModelIntent::parse(mixed).is_ok());
        assert!(ModelIntent::parse(&mixed.replace("cur", "p1")).is_err());
        assert!(ModelIntent::parse(&mixed.replace("split", "focus")).is_err());

        assert!(ModelIntent::parse(
            r#"{"act":"SEQ","steps":[{"act":"UI","pane":"p1","op":"focus"},{"act":"SPAWN","layout":"split","agent":"shell","mode":"interactive","task":"pwd"}]}"#,
        ).is_err());

        let seq2 = ModelIntent::parse(
            r#"{"act":"SEQ","steps":[{"act":"UI","pane":"p1","op":"dock","region":"left"},{"act":"SPAWN","layout":"split","dir":"right","agent":"codex"}]}"#,
        )
        .unwrap();
        assert!(matches!(seq2, ModelIntent::Seq { ref steps } if steps.len() == 2));

        let seq3 = ModelIntent::parse(
            r#"{"act":"SEQ","steps":[{"act":"UI","pane":"cur","op":"unzoom"},{"act":"UI","pane":"p1","op":"resize","dir":"h","step":"smaller"},{"act":"SPAWN","layout":"current","target":"p1","agent":"agy"}]}"#,
        )
        .unwrap();
        assert!(matches!(seq3, ModelIntent::Seq { ref steps } if steps.len() == 3));

        assert!(ModelIntent::parse(
            r#"{"act":"SEQ","steps":[{"act":"UI","pane":"p2","op":"focus"},{"act":"UI","pane":"cur","op":"zoom"}]}"#,
        ).is_ok());
        // 非法顺序与数量拦截
        assert!(ModelIntent::parse(
            r#"{"act":"SEQ","steps":[{"act":"SPAWN","layout":"current","agent":"claude"},{"act":"UI","pane":"cur","op":"zoom"}]}"#,
        )
        .is_err());
        assert!(ModelIntent::parse(
            r#"{"act":"SEQ","steps":[{"act":"SPAWN","layout":"current","agent":"claude"}]}"#,
        )
        .is_err());
    }
}
