use nlsh_core::{AgentActivity as State, AgentKind};
use serde_json::Value;

/// 只读取结构化事件类型，不从回复正文、工具输出或用户输入猜测状态。
pub(crate) fn transcript_activity(agent: AgentKind, text: &str) -> Option<State> {
    for line in text.lines().rev().take(32) {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = row["type"].as_str().unwrap_or_default();
        if agent == AgentKind::Codex && matches!(kind, "event_msg" | "response_item") {
            match row["payload"]["type"].as_str().unwrap_or_default() {
                "task_complete" | "turn_aborted" => return Some(State::Idle),
                "task_started" | "exec_command_end" | "function_call_output" => {
                    return Some(State::Running)
                }
                "agent_reasoning" | "reasoning" => return Some(State::Thinking),
                "exec_command_begin" => return Some(State::ToolRunning),
                "error" => return Some(State::Error),
                _ => continue,
            }
        }
        if matches!(agent, AgentKind::Claude | AgentKind::Pi)
            && matches!(kind, "message" | "assistant" | "user")
        {
            let msg = &row["message"];
            match msg["role"].as_str().unwrap_or_default() {
                "user" | "toolResult" => return Some(State::Running),
                "assistant" => {
                    return match msg["stopReason"]
                        .as_str()
                        .or_else(|| msg["stop_reason"].as_str())
                    {
                        Some("error") => Some(State::Error),
                        Some("toolUse" | "tool_use") => Some(State::Running),
                        Some("stop" | "end_turn" | "aborted" | "length" | "max_tokens") => {
                            Some(State::Idle)
                        }
                        _ => None,
                    }
                }
                _ => {}
            }
        }
    }
    None
}

pub fn infer_activity(
    agent: AgentKind,
    running: bool,
    exit: Option<i32>,
    tail: &[String],
    event: Option<State>,
) -> State {
    if agent == AgentKind::Shell {
        return if running {
            State::Running
        } else if exit.is_some_and(|c| c != 0) {
            State::Error
        } else {
            State::Idle
        };
    }
    // 底栏下方常有模型名和快捷键提示；只匹配仍在屏幕上的明确交互标记。
    let mut editor = false;
    for line in tail.iter().rev().take(10) {
        let s = line.trim().to_ascii_lowercase();
        if s.starts_with("waiting for your answer")
            || s.starts_with("waiting for user input")
            || s.starts_with("等待你的回答")
            || s.starts_with("请回答以下问题")
        {
            return State::WaitingInput;
        }
        if s.ends_with("[y/n]")
            || s.ends_with("(y/n)")
            || s.contains("yes, and don't ask again")
            || s.starts_with("do you want to proceed?")
            || s.starts_with("would you like to run the following command")
            || s.starts_with("allow this action?")
            || s.starts_with("是否允许执行")
            || s.starts_with("需要你的确认")
        {
            return State::WaitingConfirm;
        }
        if s.contains("escape to cancel")
            || s.contains("esc to interrupt")
            || s.contains("esc to cancel")
        {
            if s.contains("running...") || s.contains("running command") || s.contains("执行工具")
            {
                return State::ToolRunning;
            }
            if s.contains("thinking") || s.contains("思考中") {
                return State::Thinking;
            }
            return State::Running;
        }
        if agent == AgentKind::Pi && s.contains("%/") && s.contains("(auto)") {
            editor = true;
        }
        if matches!(agent, AgentKind::Codex | AgentKind::Claude)
            && (s.starts_with("❯ ") || s.starts_with("› ") || s == "❯" || s == "›")
        {
            editor = true;
        }
        if s.starts_with("error:") || s.starts_with("api error:") || s.starts_with("fatal:") {
            if !editor {
                return State::Error;
            }
        }
    }
    event.unwrap_or(if editor { State::Idle } else { State::Online })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_is_not_thinking() {
        let pi = |line: &str| infer_activity(AgentKind::Pi, false, None, &[line.into()], None);
        assert_eq!(pi("编译失败了吗？"), State::Online);
        assert_eq!(pi("test result: ok. 0 failed"), State::Online);
        assert_eq!(pi("0.0%/1.0M (auto)"), State::Idle);
        assert_eq!(pi("⠏ Running... (escape to cancel)"), State::ToolRunning);
        assert_eq!(pi("Waiting for your answer…"), State::WaitingInput);
        assert_eq!(pi("Continue? [Y/n]"), State::WaitingConfirm);
        assert_eq!(pi("Thinking (esc to interrupt)"), State::Thinking);
    }
    #[test]
    fn latest_event_wins() {
        let log = r#"{"type":"event_msg","payload":{"type":"exec_command_begin"}}
{"type":"event_msg","payload":{"type":"task_complete"}}"#;
        assert_eq!(
            transcript_activity(AgentKind::Codex, log),
            Some(State::Idle)
        );
        assert_eq!(
            transcript_activity(
                AgentKind::Pi,
                r#"{"type":"message","message":{"role":"assistant","stopReason":"error"}}"#
            ),
            Some(State::Error)
        );
        assert_eq!(
            transcript_activity(
                AgentKind::Claude,
                r#"{"type":"assistant","message":{"role":"assistant","stop_reason":"end_turn"}}"#
            ),
            Some(State::Idle)
        );
    }
}
