use nlsh_core::{AgentKind, SpawnMode};

const PLACEHOLDER: &str = "{{RAW}}";

/// POSIX 单引号安全转义：除换行外全部字符处于字面量惰性状态
pub fn shell_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// 把命令模板中的 {{RAW}} 替换为安全单引号转义后的原文
pub fn resolve_raw(cmd: &str, raw: &str) -> String {
    let Some(pos) = cmd.find(PLACEHOLDER) else {
        return cmd.to_string();
    };
    let before = &cmd[..pos];
    let after = &cmd[pos + PLACEHOLDER.len()..];
    let before = before
        .strip_suffix('"')
        .or_else(|| before.strip_suffix('\''))
        .unwrap_or(before);
    let after = after
        .strip_prefix('"')
        .or_else(|| after.strip_prefix('\''))
        .unwrap_or(after);
    format!("{before}{}{after}", shell_quote(raw))
}

const AGENT_WORDS: &[&str] = &[
    "claude code",
    "claude",
    "克劳德",
    "可劳德",
    "codex",
    "扣德克斯",
    "口戴克斯",
    "antigravity",
    "agy",
    "阿吉",
    "小蓝",
    "opencode",
    "open code",
    "开放代码",
    "欧喷扣德",
    "oc",
    "pi",
    "派",
    "omp",
    "terminal",
    "shell",
    "面板",
    "窗口",
    "终端",
    "标签页",
    "tab",
];

const PLACE_TOKENS: &[&str] = &[
    "在当前面板", "在当前窗口", "在左边", "在右边", "在左侧", "在右侧", "在上面", "在下面",
    "在上方", "在下方", "当前面板", "当前窗口", "这个面板", "这个窗口", "新面板", "新窗口",
    "左上角", "右上角", "左下角", "右下角", "左边", "右边", "左侧", "右侧", "上面", "下面",
    "上方", "下方", "旁边", "那块", "那里", "这儿", "这里", "原地", "直接", "就在", "里面",
    "里", "在", "去", "到",
];

const SPAWN_VERBS: &[&str] = &[
    "重新打开", "打开一个", "开一个", "堆叠一个", "新建一个", "拉起一个", "启动一个", "开个",
    "放个", "放一个", "来个", "来一个", "加个", "加一个", "堆叠", "分屏", "打开", "新建",
    "启动", "拉起", "开启", "运行", "开",
];

const PRE_AGENT_CONNECTORS: &[&str] = &[
    "然后再", "然后", "接着", "顺便", "直接", "就在", "再",
];

const CONNECTOR_WORDS: &[&str] = &[
    "帮我用", "帮我", "帮忙", "麻烦", "请", "让他", "让它", "叫他", "叫它", "叫", "让", "用",
    "给我", "专门用来", "专门", "用来", "顺便", "顺手", "顺带", "然后", "再去", "去",
];

const FILLER_ONLY: &[&str] = &[
    "一下", "吧", "啊", "呢", "呀", "看看", "窗口", "面板", "终端", "直接启动",
];

const LAYOUT_PREAMBLE_HINTS: &[&str] = &[
    "先", "把", "放大", "全屏", "还原", "停靠", "堆叠", "交换", "调大", "调小", "关掉", "关闭",
    "切到", "切换", "移到", "移去", "放到", "去到", "分一栏", "分屏",
];

fn agent_aliases(agent: AgentKind) -> &'static [&'static str] {
    match agent {
        AgentKind::Claude => &["claude code", "claude", "克劳德", "可劳德"],
        AgentKind::Codex => &["codex", "扣德克斯", "口戴克斯"],
        AgentKind::Agy => &["antigravity", "agy", "阿吉", "小蓝"],
        AgentKind::Pi => &["omp", "pi", "派"],
        AgentKind::External(_) => &[],
        AgentKind::OpenCode => &["open code", "opencode", "开放代码", "欧喷扣德", "oc"],
        AgentKind::Shell => &["terminal", "shell", "面板", "窗口", "终端", "标签页", "tab"],
    }
}

fn find_agent_pos_ci(s: &str, agent: AgentKind) -> Option<usize> {
    let low = s.to_lowercase();
    let mut best: Option<usize> = None;
    for &pat in agent_aliases(agent) {
        let pl = pat.to_lowercase();
        let mut search_from = 0usize;
        while let Some(rel) = low[search_from..].find(&pl) {
            let pos = search_from + rel;
            let after = &s[pos + pat.len()..];
            let ok_right = !pat.is_ascii()
                || !pat.chars().all(|c| c.is_ascii_alphanumeric())
                || !after
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    .unwrap_or(false);
            let ok_left = !pat.is_ascii()
                || !pat.chars().all(|c| c.is_ascii_alphanumeric())
                || !s[..pos]
                    .chars()
                    .next_back()
                    .map(|c| c.is_ascii_alphanumeric() || c == '_')
                    .unwrap_or(false);
            if ok_left && ok_right {
                best = Some(best.map(|b| b.min(pos)).unwrap_or(pos));
                break;
            }
            search_from = pos + pat.len().max(1);
        }
    }
    best
}

fn strip_pane_ref_prefix(s: &str) -> Option<&str> {
    let rest = s.strip_prefix('p').or_else(|| s.strip_prefix('P'))?;
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return None;
    }
    let after_id = &rest[digits_len..];
    // 防止误伤普通英文单词
    if after_id
        .chars()
        .next()
        .map(|c| c.is_ascii_alphanumeric() || c == '_')
        .unwrap_or(false)
    {
        return None;
    }
    let mut r = after_id.trim_start();
    for suffix in ["面板里", "窗口里", "面板中", "窗口中", "里面", "面板", "窗口", "里", "中"] {
        if let Some(next) = r.strip_prefix(suffix) {
            r = next;
            break;
        }
    }
    Some(strip_leading_punct_ws(r))
}

fn strip_leading_punct_ws(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_whitespace() || "，,。：:；;、-—~".contains(c))
}

fn strip_word_ci<'a>(s: &'a str, pat: &str) -> Option<&'a str> {
    let sl = s.to_lowercase();
    let pl = pat.to_lowercase();
    if sl.starts_with(&pl) {
        let rest = &s[pat.len()..];
        // 对纯 ASCII 单词确保边界（防止 "pi" 误切 "ping"）
        if pat.is_ascii()
            && pat.chars().all(|c| c.is_ascii_alphanumeric())
            && rest
                .chars()
                .next()
                .map(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                .unwrap_or(false)
        {
            return None;
        }
        return Some(rest);
    }
    None
}

/// 确定性剥离口语开窗引导词（如“在右边开个 claude 帮我查下 auth.rs 报错” -> Some("查下 auth.rs 报错")）
/// 同时兼容复合 SEQ 句（如“先把主面板放大，然后再直接用 claude 查下报错，顺便看下日志” -> Some("查下报错，顺便看下日志")）
pub fn strip_spawn_preamble(raw: &str, agent: AgentKind) -> Option<String> {
    let mut cur = strip_leading_punct_ws(raw.trim());
    if cur.is_empty() {
        return None;
    }

    // 复合构图前置从句跳过：若 agent 词之前存在分隔符 + 构图调整暗示，直接跳至包含目标 agent 的从句起点
    if let Some(agent_pos) = find_agent_pos_ci(cur, agent) {
        let prefix = &cur[..agent_pos];
        let has_layout_hint = LAYOUT_PREAMBLE_HINTS.iter().any(|h| prefix.contains(h));
        if has_layout_hint {
            let mut best_cut: Option<usize> = None;
            for sep in ["，", ",", "；", ";", "然后再", "然后", "接着", "顺便", "再"] {
                if let Some(idx) = prefix.rfind(sep) {
                    let candidate = idx + sep.len();
                    if candidate <= agent_pos {
                        best_cut = Some(best_cut.map(|b| b.max(candidate)).unwrap_or(candidate));
                    }
                }
            }
            if let Some(cut) = best_cut {
                cur = strip_leading_punct_ws(&cur[cut..]);
            }
        }
    }

    let mut seen_agent = false;

    // 多轮剥离开头方位 / 目录词 / 开窗动词 / Agent 名称 / 连接词（保留 agent 之后的后续任务从句）
    for _ in 0..10 {
        let before = cur;
        cur = strip_leading_punct_ws(cur);

        // 跳过类似 "去 xxx 目录" 或 "在 xxx 下" 的目录引导片段
        if !seen_agent {
            if let Some(after_go) = cur.strip_prefix("去").or_else(|| cur.strip_prefix("到")) {
                if let Some(pos) = after_go.find("目录") {
                    if pos <= 48 {
                        cur = strip_leading_punct_ws(&after_go[pos + "目录".len()..]);
                        continue;
                    }
                }
            }
            if let Some(after_in) = cur.strip_prefix("在") {
                if let Some(pos) = after_in.find("目录下") {
                    if pos <= 48 {
                        cur = strip_leading_punct_ws(&after_in[pos + "目录下".len()..]);
                        continue;
                    }
                }
            }
            if let Some(rest) = strip_pane_ref_prefix(cur) {
                cur = rest;
                continue;
            }
            let mut pre_matched = false;
            for &c in PRE_AGENT_CONNECTORS {
                if let Some(rest) = cur.strip_prefix(c) {
                    cur = strip_leading_punct_ws(rest);
                    pre_matched = true;
                    break;
                }
            }
            if pre_matched {
                continue;
            }
        }

        let mut matched = false;
        if !seen_agent {
            for &p in PLACE_TOKENS {
                if let Some(rest) = cur.strip_prefix(p) {
                    cur = strip_leading_punct_ws(rest);
                    matched = true;
                    break;
                }
            }
            if matched {
                continue;
            }

            for &v in SPAWN_VERBS {
                if let Some(rest) = cur.strip_prefix(v) {
                    cur = strip_leading_punct_ws(rest);
                    matched = true;
                    break;
                }
            }
            if matched {
                continue;
            }
        }

        for &a in AGENT_WORDS {
            if let Some(rest) = strip_word_ci(cur, a) {
                cur = strip_leading_punct_ws(rest);
                seen_agent = true;
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }

        for &c in CONNECTOR_WORDS {
            if let Some(rest) = cur.strip_prefix(c) {
                cur = strip_leading_punct_ws(rest);
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }

        if cur == before {
            break;
        }
    }

    // 剥离尾部客套词如 "吧"、"面板"
    let mut final_text = cur.trim().trim_end_matches(|c: char| "，,。！？!?".contains(c));
    if let Some(stripped) = final_text.strip_prefix("的") {
        final_text = stripped.trim();
    }
    if final_text.is_empty() || FILLER_ONLY.contains(&final_text) {
        return None;
    }
    Some(final_text.to_string())
}

/// 根据 docs/03-agent-telemetry.md 1.1 节规格构造五大 Agent 与 Shell 的面板启动命令
pub fn build_agent_launch_cmd(
    agent: AgentKind,
    mode: Option<SpawnMode>,
    task: Option<&str>,
    raw_input: &str,
) -> String {
    let extracted_task: Option<String> = match task {
        None => None,
        Some(t) => {
            let trimmed = t.trim();
            if trimmed == PLACEHOLDER {
                strip_spawn_preamble(raw_input, agent)
            } else if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
    };

    let is_batch = matches!(mode, Some(SpawnMode::Batch));

    match agent {
        AgentKind::Shell => match extracted_task {
            Some(cmd) => cmd,
            None => String::new(),
        },
        AgentKind::Claude => match (is_batch, extracted_task) {
            (false, None) => "claude".to_string(),
            (false, Some(t)) => format!("claude {}", shell_quote(&t)),
            (true, Some(t)) => format!("claude -p {}", shell_quote(&t)),
            (true, None) => "claude".to_string(),
        },
        AgentKind::Codex => match (is_batch, extracted_task) {
            (false, None) => "codex".to_string(),
            (false, Some(t)) => format!("codex {}", shell_quote(&t)),
            (true, Some(t)) => format!("codex exec {}", shell_quote(&t)),
            (true, None) => "codex".to_string(),
        },
        AgentKind::Agy => match (is_batch, extracted_task) {
            (false, None) => "agy".to_string(),
            (false, Some(t)) => format!("agy -i {}", shell_quote(&t)),
            (true, Some(t)) => format!("agy -p {}", shell_quote(&t)),
            (true, None) => "agy".to_string(),
        },
        AgentKind::Pi => match (is_batch, extracted_task) {
            (false, None) => "pi".to_string(),
            (false, Some(t)) => format!("pi {}", shell_quote(&t)),
            (true, Some(t)) => format!("pi -p {}", shell_quote(&t)),
            (true, None) => "pi".to_string(),
        },
        AgentKind::External(_) => {
            let Some(e)=agent.adapter() else{return String::new()};
            let mut args=vec![shell_quote(&e.program)];
            args.extend(e.args.iter().map(|s|shell_quote(s)));
            if let Some(t)=extracted_task{
                args.extend(e.prompt_flag.iter().map(|s|shell_quote(s)));
                args.push(shell_quote(&t));
            }
            args.join(" ")
        }
        AgentKind::OpenCode => match (is_batch, extracted_task) {
            (false, None) => "opencode".to_string(),
            (false, Some(t)) => format!("opencode --prompt {}", shell_quote(&t)),
            (true, Some(t)) => format!("opencode run {}", shell_quote(&t)),
            (true, None) => "opencode".to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_preamble_extracts_task_or_returns_none_for_pure_launch() {
        assert_eq!(
            strip_spawn_preamble("在右边开个 claude 帮我排查 auth.rs 登录报错", AgentKind::Claude),
            Some("排查 auth.rs 登录报错".into())
        );
        assert_eq!(
            strip_spawn_preamble("左下角堆叠一个 codex，让他写一下布局树单测", AgentKind::Codex),
            Some("写一下布局树单测".into())
        );
        assert_eq!(
            strip_spawn_preamble("去 stcmd 目录开个 agy 看下代码", AgentKind::Agy),
            Some("看下代码".into())
        );
        assert_eq!(strip_spawn_preamble("在右边开个 claude", AgentKind::Claude), None);
        assert_eq!(strip_spawn_preamble("打开一个面板", AgentKind::Shell), None);
        assert_eq!(
            strip_spawn_preamble("直接启动 claude", AgentKind::Claude),
            None
        );
        assert_eq!(
            strip_spawn_preamble("就在当前面板启动 codex 帮我排查 Cargo.toml 错误", AgentKind::Codex),
            Some("排查 Cargo.toml 错误".into())
        );
        assert_eq!(
            strip_spawn_preamble(
                "先把左边面板停靠到左下角，再在右边开个 agy 帮我排查构建报错，顺便看下日志",
                AgentKind::Agy
            ),
            Some("排查构建报错，顺便看下日志".into())
        );
        assert_eq!(
            strip_spawn_preamble("把主面板放大然后直接用 claude 查下登录报错", AgentKind::Claude),
            Some("查下登录报错".into())
        );
        assert_eq!(
            strip_spawn_preamble("在 p2 里启动 pi 专门跑 clippy 检查", AgentKind::Pi),
            Some("跑 clippy 检查".into())
        );
        assert_eq!(
            strip_spawn_preamble("先把 p1 关掉然后直接开个 opencode", AgentKind::OpenCode),
            None
        );
    }

    #[test]
    fn build_launch_cmd_matches_all_five_agents() {
        assert_eq!(
            build_agent_launch_cmd(AgentKind::Claude, None, None, "在右边开个 claude"),
            "claude"
        );
        assert_eq!(
            build_agent_launch_cmd(
                AgentKind::Codex,
                Some(SpawnMode::Interactive),
                Some("{{RAW}}"),
                "开个面板用 codex 帮我补全单测"
            ),
            "codex '补全单测'"
        );
        assert_eq!(
            build_agent_launch_cmd(
                AgentKind::Agy,
                Some(SpawnMode::Interactive),
                Some("{{RAW}}"),
                "去 stcmd 目录开个 agy 看下代码"
            ),
            "agy -i '看下代码'"
        );
        assert_eq!(
            build_agent_launch_cmd(
                AgentKind::Pi,
                Some(SpawnMode::Batch),
                Some("{{RAW}}"),
                "左下角堆叠一个 pi 面板专门跑 lint 检查"
            ),
            "pi -p '跑 lint 检查'"
        );
        assert_eq!(
            build_agent_launch_cmd(
                AgentKind::OpenCode,
                Some(SpawnMode::Interactive),
                Some("{{RAW}}"),
                "用 opencode 修复一下 config'test"
            ),
            r#"opencode --prompt '修复一下 config'\''test'"#
        );
    }

    #[test]
    fn resolve_raw_keeps_injection_inert() {
        assert_eq!(
            resolve_raw("claude -p \"{{RAW}}\"", "$(rm -rf ~); ls"),
            "claude -p '$(rm -rf ~); ls'"
        );
    }
}
