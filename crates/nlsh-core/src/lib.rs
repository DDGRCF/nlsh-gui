pub mod agents;
pub mod config;
pub mod protocol;
pub mod types;

pub use config::{AppConfig, FileConfig, LoadOverrides};
pub use protocol::{
    panel_grammar, clean_cmd, is_agent_batch, is_tui, system_prompt_full, DispatchOutcome, ModelIntent, CORE_TOOLS,
    GBNF_GRAMMAR, SUMMARIZE_GBNF, SUMMARIZE_SYSTEM_PROMPT, SYSTEM_PROMPT,
};
pub use types::{
    format_tokens_compact, AgentActivity, AgentKind, Axis, ContextUsage, Dir, EnvSnapshot,
    FocusTarget, InputMode, NormalizedRect, PaneId, QuotaInfo, QuotaWindow, Region, SpawnLayout,
    SpawnMode, Step, UiOp,
};

/// Agent 的会话名和终端 OSC 标题都来自外部，只使用有界的单行文本。
pub fn native_title(raw: &str) -> Option<String> {
    let text: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).take(256).collect();
    let title = text.trim();
    (!title.is_empty()).then(|| title.to_owned())
}
