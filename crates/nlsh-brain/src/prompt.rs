use nlsh_core::{AgentKind, EnvSnapshot};
use nlsh_policy::ToolEntry;

/// 段 2：环境层（PANES + PWD + LS 前 30 项）
pub fn build_env_prefix(panes_block: &str, env: &EnvSnapshot) -> String {
    let files_slice: Vec<&str> = env.files.iter().take(30).map(|s| s.as_str()).collect();
    format!(
        "{}PWD:{}\nLS:{}\n",
        panes_block,
        env.cwd,
        files_slice.join(" ")
    )
}

/// 段 3：瞬时层（Top-3 TOOLS + 用户输入 + 可选 1 次自愈报错）
pub fn build_turn_input(
    tools: &[ToolEntry],
    user_input: &str,
    retry_hint: Option<&str>,
) -> String {
    let mut s = String::new();
    if tools.is_empty() {
        s.push_str("TOOLS: none\n");
    } else {
        s.push_str("TOOLS:\n");
        for t in tools.iter().take(3) {
            s.push_str(&format!("{}: {}\n", t.id, t.usage));
        }
    }
    s.push_str(&format!("IN:{user_input}\n"));
    if let Some(err) = retry_hint {
        s.push_str(&format!("{err}\n"));
    }
    s.push_str(" /no_think<|im_end|>\n<|im_start|>assistant\n");
    s
}

/// 后台 Context B：L2 语义标题总结 Prompt
pub fn build_summarize_prompt(agent: AgentKind, cwd: &str, tail: &[String]) -> String {
    let cwd_tail = std::path::Path::new(cwd)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| cwd.to_string());
    let mut s = format!("AGENT:{} PWD:{cwd_tail}\nTAIL:\n", agent.as_str());
    for line in tail.iter().rev().take(15).rev() {
        let clipped: String = line.chars().take(100).collect();
        s.push_str(&clipped);
        s.push('\n');
    }
    s.push_str(" /no_think<|im_end|>\n<|im_start|>assistant\n");
    s
}

/// 兼容 stcmd v8 权重格式的 Prompt 拼接（用于 v10 训练完成前实机联调）
pub fn build_v8_compat_prompt(env: &EnvSnapshot, tools: &[ToolEntry], user_input: &str) -> String {
    let files_slice: Vec<&str> = env.files.iter().take(30).map(|s| s.as_str()).collect();
    let mut s = format!("PWD:{}\nLS:{}\n", env.cwd, files_slice.join(" "));
    if tools.is_empty() {
        s.push_str("TOOLS: none\n");
    } else {
        s.push_str("TOOLS:\n");
        for t in tools.iter().take(3) {
            s.push_str(&format!("{}: {}\n", t.id, t.usage));
        }
    }
    s.push_str(&format!(
        "SILENCE:800\nASR:{user_input} /no_think<|im_end|>\n<|im_start|>assistant\n"
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_segments_match_spec() {
        let env = EnvSnapshot {
            cwd: "/home/r/work".into(),
            files: vec!["Cargo.toml".into(), "src".into()],
            ..Default::default()
        };
        let seg2 = build_env_prefix("PANES:\np1*(left,idle,shell,—): 新终端\n", &env);
        assert!(seg2.contains("PANES:\np1*"));
        assert!(seg2.contains("PWD:/home/r/work"));
        assert!(seg2.contains("LS:Cargo.toml src"));

        let seg3 = build_turn_input(&[], "帮我看看日志", Some("RETRY_ERR: 无命令"));
        assert!(seg3.contains("TOOLS: none"));
        assert!(seg3.contains("IN:帮我看看日志"));
        assert!(seg3.contains("RETRY_ERR: 无命令"));
        assert!(seg3.contains("/no_think<|im_end|>"));
    }
}
