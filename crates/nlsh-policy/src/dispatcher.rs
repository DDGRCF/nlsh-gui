use crate::guard::{path_cache, BUILTINS};
use nlsh_core::InputMode;
use std::collections::HashSet;
use tree_sitter::Parser;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchDecision {
    /// 合法原生 Bash：零延迟直通目标面板 PTY（! 前缀会顺便过策略校验标志）
    NativePass { cmd: String, force_policy: bool },
    /// 自然语言 / 语音谐音 / 多面板调度 / 开窗启动 Agent：送入路由与推理管线
    NlRoute { text: String },
    /// 空输入
    Empty,
}

const NL_ENGLISH_VERBS_OR_AGENTS: &[&str] = &[
    "claude",
    "codex",
    "agy",
    "pi",
    "opencode",
    "gemini",
    "cursor-agent",
    "crush",
    "open",
    "find",
    "show",
    "help",
    "please",
    "tell",
    "ask",
    "make",
    "create",
    "check",
    "fix",
    "list",
    "run",
    "start",
    "switch",
    "focus",
    "resize",
    "close",
    "swap",
];

const SIMPLE_CJK_ARG_CMDS: &[&str] = &["cd", "ls", "mkdir", "rm", "cp", "mv", "cat", "nvim", "vim"];

const ZH_INTENT_MARKERS: &[char] = &[
    '的', '把', '帮', '开', '个', '在', '用', '让', '请', '给', '去', '到', '看', '写', '查',
    '找', '删', '放', '换', '调', '停', '关', '是', '这', '那', '么', '吗', '了', '吧', '呢',
];

fn is_cjk(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
        || ('\u{3000}'..='\u{303F}').contains(&c)
        || ('\u{FF00}'..='\u{FFEF}').contains(&c)
}

/// 扫描引号外部字符：返回（引号外是否含 CJK、引号外片段列表）
fn scan_unquoted(input: &str) -> (bool, Vec<String>) {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut has_cjk = false;
    let mut unquoted = String::new();
    let mut segments = Vec::new();

    for ch in input.chars() {
        if escaped {
            escaped = false;
            if !in_single && !in_double {
                unquoted.push(ch);
            }
            continue;
        }
        if ch == '\\' && !in_single {
            escaped = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            continue;
        }
        if !in_single && !in_double {
            if is_cjk(ch) {
                has_cjk = true;
            }
            unquoted.push(ch);
        } else if !unquoted.trim().is_empty() {
            segments.push(std::mem::take(&mut unquoted));
        }
    }
    if !unquoted.trim().is_empty() {
        segments.push(unquoted);
    }
    (has_cjk, segments)
}

fn looks_like_shell_path_or_assign(tok: &str) -> bool {
    tok.contains('/')
        || tok.starts_with("./")
        || tok.starts_with("../")
        || tok.starts_with("~/")
        || (tok.contains('=') && !tok.starts_with('='))
}

fn check_bare_english_nl(cmd_name: &str, args: &[String]) -> bool {
    if !NL_ENGLISH_VERBS_OR_AGENTS.contains(&cmd_name) {
        return false;
    }
    if args.len() < 3 {
        return false;
    }
    let bare_words = args
        .iter()
        .filter(|a| {
            !a.starts_with('-')
                && !a.contains('/')
                && !a.contains('.')
                && !a.contains('=')
                && !a.starts_with('"')
                && !a.starts_with('\'')
                && a.chars().all(|c| c.is_ascii_alphabetic())
        })
        .count();
    bare_words >= 3
}

/// 基于 tree-sitter-bash + 引号感知语义守卫的输入分流器
pub fn classify_input(
    input: &str,
    mode: InputMode,
    aliases: &HashSet<String>,
) -> DispatchDecision {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return DispatchDecision::Empty;
    }

    // 1. 显式模式/前缀最高优先
    match mode {
        InputMode::ForceBash => {
            let cmd = trimmed.strip_prefix('!').unwrap_or(trimmed).trim();
            return if cmd.is_empty() {
                DispatchDecision::Empty
            } else {
                DispatchDecision::NativePass {
                    cmd: cmd.to_string(),
                    force_policy: true,
                }
            };
        }
        InputMode::ForceNl => {
            let text = trimmed.strip_prefix('?').unwrap_or(trimmed).trim();
            return if text.is_empty() {
                DispatchDecision::Empty
            } else {
                DispatchDecision::NlRoute {
                    text: text.to_string(),
                }
            };
        }
        InputMode::Auto => {}
    }

    if let Some(rest) = trimmed.strip_prefix('!') {
        let cmd = rest.trim();
        return if cmd.is_empty() {
            DispatchDecision::Empty
        } else {
            DispatchDecision::NativePass {
                cmd: cmd.to_string(),
                force_policy: true,
            }
        };
    }
    if let Some(rest) = trimmed.strip_prefix('?') {
        let text = rest.trim();
        return if text.is_empty() {
            DispatchDecision::Empty
        } else {
            DispatchDecision::NlRoute {
                text: text.to_string(),
            }
        };
    }

    // 2. 引号外中文快速检查（允许 git commit -m "修复"，拦截自然语言句，兼容 cd 文档）
    let (has_unquoted_cjk, _) = scan_unquoted(trimmed);
    if has_unquoted_cjk {
        if let Some(argv) = shlex::split(trimmed) {
            if let Some(first) = argv.first() {
                let first_has_cjk = first.chars().any(is_cjk);
                if !first_has_cjk && SIMPLE_CJK_ARG_CMDS.contains(&first.as_str()) && argv.len() == 2
                {
                    let arg = &argv[1];
                    let has_punct = arg
                        .chars()
                        .any(|c| "，。！？、；：“”‘’（）".contains(c));
                    let has_nl_marker = arg.chars().any(|c| ZH_INTENT_MARKERS.contains(&c));
                    if !has_punct && !has_nl_marker {
                        return DispatchDecision::NativePass {
                            cmd: trimmed.to_string(),
                            force_policy: false,
                        };
                    }
                }
            }
        }
        return DispatchDecision::NlRoute {
            text: trimmed.to_string(),
        };
    }

    // 3. tree-sitter-bash 语法树验证
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .is_err()
    {
        return DispatchDecision::NlRoute {
            text: trimmed.to_string(),
        };
    }
    let Some(tree) = parser.parse(trimmed, None) else {
        return DispatchDecision::NlRoute {
            text: trimmed.to_string(),
        };
    };
    let root = tree.root_node();
    if root.has_error() || root.child_count() == 0 {
        return DispatchDecision::NlRoute {
            text: trimmed.to_string(),
        };
    }

    // 4. 遍历 command 节点检查首词可执行性与英语自然语言模式
    let path_set = path_cache();
    let bytes = trimmed.as_bytes();
    let mut commands_checked = 0usize;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let kind = node.kind();
        if kind == "command" {
            commands_checked += 1;
            let mut cmd_name: Option<String> = None;
            let mut args: Vec<String> = Vec::new();
            let mut cur = node.walk();
            for child in node.named_children(&mut cur) {
                match child.kind() {
                    "variable_assignment" | "file_redirect" | "herestring_redirect" => {}
                    "command_name" => {
                        if let Ok(t) = child.utf8_text(bytes) {
                            cmd_name = Some(t.to_string());
                        }
                    }
                    _ => {
                        if let Ok(t) = child.utf8_text(bytes) {
                            args.push(t.to_string());
                        }
                    }
                }
            }
            if let Some(name) = cmd_name {
                let base = std::path::Path::new(&name)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| name.clone());
                let known = BUILTINS.contains(&base.as_str())
                    || aliases.contains(&base)
                    || path_set.contains(&base)
                    || looks_like_shell_path_or_assign(&name);
                if !known {
                    return DispatchDecision::NlRoute {
                        text: trimmed.to_string(),
                    };
                }
                if check_bare_english_nl(&base, &args) {
                    return DispatchDecision::NlRoute {
                        text: trimmed.to_string(),
                    };
                }
            }
        } else {
            let mut cur = node.walk();
            for child in node.named_children(&mut cur) {
                stack.push(child);
            }
        }
    }

    if commands_checked == 0 {
        // 允许纯变量赋值如 FOO=bar 或控制结构，若是未知单字已在前面拒绝
        let first_word = trimmed.split_whitespace().next().unwrap_or("");
        if !looks_like_shell_path_or_assign(first_word)
            && !["for", "while", "until", "if", "case", "{"].contains(&first_word)
        {
            return DispatchDecision::NlRoute {
                text: trimmed.to_string(),
            };
        }
    }

    DispatchDecision::NativePass {
        cmd: trimmed.to_string(),
        force_policy: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatcher_handles_eight_boundary_cases() {
        let aliases = HashSet::new();

        assert!(matches!(
            classify_input("ls -la /tmp", InputMode::Auto, &aliases),
            DispatchDecision::NativePass { .. }
        ));
        assert!(matches!(
            classify_input(r#"git commit -m "修复登录超时""#, InputMode::Auto, &aliases),
            DispatchDecision::NativePass { .. }
        ));
        assert!(matches!(
            classify_input("cd 文档", InputMode::Auto, &aliases),
            DispatchDecision::NativePass { .. }
        ));
        assert!(matches!(
            classify_input("./scripts/build.sh --release", InputMode::Auto, &aliases),
            DispatchDecision::NativePass { .. }
        ));
        assert!(matches!(
            classify_input("codex fix this auth bug", InputMode::Auto, &aliases),
            DispatchDecision::NlRoute { .. }
        ));
        assert!(matches!(
            classify_input("帮我右边开个 claude", InputMode::Auto, &aliases),
            DispatchDecision::NlRoute { .. }
        ));
        assert!(matches!(
            classify_input("!echo hello | sh", InputMode::Auto, &aliases),
            DispatchDecision::NativePass {
                force_policy: true,
                ..
            }
        ));
        assert!(matches!(
            classify_input("?ls -la", InputMode::Auto, &aliases),
            DispatchDecision::NlRoute { .. }
        ));
        assert!(matches!(
            classify_input("git status 顺便看下日志", InputMode::Auto, &aliases),
            DispatchDecision::NlRoute { .. }
        ));
    }

    #[test]
    fn dispatcher_respects_explicit_mode_and_aliases() {
        let mut aliases = HashSet::new();
        aliases.insert("ll".to_string());
        assert!(matches!(
            classify_input("ll -h", InputMode::Auto, &aliases),
            DispatchDecision::NativePass { .. }
        ));
        assert!(matches!(
            classify_input("ls", InputMode::ForceNl, &aliases),
            DispatchDecision::NlRoute { .. }
        ));
        assert!(matches!(
            classify_input("随便什么", InputMode::ForceBash, &aliases),
            DispatchDecision::NativePass { .. }
        ));
    }
}
