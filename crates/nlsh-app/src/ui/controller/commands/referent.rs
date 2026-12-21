//! Resolve explicit conversation references locally before planning a UI operation.
use crate::ui::controller::*;
use anyhow::{bail, ensure, Context};
use nlsh_layout::PaneRegistry;
use nlsh_telemetry::{history, AgentProcessBinding};

#[derive(Debug, PartialEq)]
enum Target {
    Current,
    Previous,
    Id(PaneId),
    Agent(AgentKind),
    State(String),
    Topic {
        key: String,
        history_only: bool,
        title_only: bool,
        kind: Option<AgentKind>,
    },
}

fn normalized(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn subject(text: &str) -> Option<&str> {
    if let Some((from, _)) = handoff::parse(text) {
        return Some(from);
    }
    let first = text
        .split(['，', ',', '；', ';'])
        .next()?
        .split("然后")
        .next()?
        .trim();
    let s = first
        .trim_start_matches("请")
        .trim_start_matches("帮我")
        .trim_start_matches("先")
        .trim_start_matches(['把', '将'])
        .trim();
    for op in [
        "最大化",
        "放大",
        "隐藏",
        "最小化",
        "调出",
        "切换到",
        "切到",
        "聚焦",
        "回到",
        "切回",
        "找到",
        "关闭",
        "关掉",
        "唤回",
    ] {
        if let Some(v) = s.strip_prefix(op).or_else(|| s.strip_suffix(op)) {
            return Some(v.trim());
        }
    }
    ["往左", "往右", "往上", "往下", "移到", "挪到", "放到"]
        .iter()
        .find_map(|op| s.split_once(op).map(|(s, _)| s.trim()))
}

fn target(raw: &str, handoff: bool) -> Option<Target> {
    let text = normalized(raw);
    let s = text.as_str();
    if s.is_empty() || PaneId::parse(s).is_some() || AgentKind::from_name(s).is_some() {
        return None;
    }
    let mut core = s;
    for suffix in [
        "对话", "会话", "窗口", "面板", "终端", "聊天", "任务", "工作",
    ] {
        if let Some(t) = s.strip_suffix(suffix) {
            core = t.trim_end_matches('的');
            break;
        }
    }
    if matches!(
        core,
        "当前"
            | "这个"
            | "这次"
            | "本次"
            | "这段"
            | "这条"
            | "现在"
            | "现在这个"
            | "当前这个"
            | "这里"
            | "当前聚焦"
            | "本次聚焦"
            | "这次聚焦"
            | "我当前聚焦"
            | "我正在操作"
            | "选中"
            | "聚焦"
            | "当前正在处理"
            | "正在聚焦"
            | "现在聚焦"
            | "当前选中"
            | "我正在看"
            | "我现在看"
            | "我正在用"
    ) {
        return Some(Target::Current);
    }
    if matches!(
        core,
        "刚才"
            | "刚才那个"
            | "刚才选中"
            | "前一个"
            | "刚刚那个"
            | "上一个"
            | "上一块"
            | "上次那个"
            | "之前那个"
            | "刚才聚焦"
            | "上一个聚焦"
            | "刚才看"
            | "上个"
    ) {
        return Some(Target::Previous);
    }
    if let Some(id) = PaneId::parse(core) {
        return Some(Target::Id(id));
    }
    if let Some(agent) = AgentKind::from_name(core) {
        return Some(Target::Agent(agent));
    }
    let mut key = core;
    let mut kind = None;
    if let Some((prefix, end)) = core.rsplit_once("的那个") {
        if let Some(a) = AgentKind::from_name(end) {
            kind = Some(a);
            key = prefix;
        }
    }
    let before = key;
    key = key.trim_end_matches("那个").trim_end_matches("这个").trim_end_matches("这段").trim_end_matches('的');
    let marker = key != before || core != s || kind.is_some();
    if [
        "等待确认",
        "等我确认",
        "正在工作",
        "等我点头",
        "正在思考",
        "正在执行工具",
        "等待输入",
        "出错",
        "报错",
        "空闲",
        "思考中",
    ]
    .contains(&key)
    {
        return handoff.then(|| Target::State(core.to_string()));
    }
    if !handoff && ["隐藏", "左边", "右边", "上面", "下面"].contains(&key) {
        return None;
    }
    let trimmed = key
        .trim_start_matches("刚才")
        .trim_start_matches("之前")
        .trim_start_matches("正在");
    let mut title_only = false;
    let mut history_only = false;
    let mut marked = false;
    for p in [
        "标题包含",
        "标题叫",
        "标题为",
        "标题是",
        "标题",
        "对话里提到过",
        "提到过",
        "提到",
        "聊过",
        "讨论过",
        "讨论",
        "聊",
        "在处理",
        "处理",
        "在排查",
        "排查",
        "负责",
        "关于",
        "在做",
        "在改",
        "做",
        "修复",
        "修",
    ] {
        if let Some(q) = trimmed.strip_prefix(p) {
            title_only = p.starts_with("标题");
            history_only = matches!(
                p,
                "对话里提到过" | "提到过" | "提到" | "聊过" | "讨论过" | "讨论" | "聊"
            );
            marked = true;
            key = q;
            break;
        }
    }
    if key.starts_with(['「', '“', '"']) && key.ends_with(['」', '”', '"']) {
        title_only = !history_only;
        key = key.trim_matches(['「', '」', '“', '”', '"']);
        marked = true;
    }
    if !marked
        && !handoff
        && !(marker && (s.ends_with("对话") || s.ends_with("会话") || s.ends_with("那个")))
    {
        return None;
    }
    if !marked
        && handoff
        && matches!(
            s,
            "它" | "任务" | "工作" | "当前任务" | "当前工作" | "这个工作" | "这个任务"
        )
    {
        return None;
    }
    if !handoff && !marker && !title_only && !history_only {
        return None;
    }
    if AgentKind::from_name(key).is_some() && !marked {
        return None;
    }
    Some(Target::Topic {
        key: key.to_owned(),
        history_only,
        title_only,
        kind,
    })
}

fn parse(text: &str) -> Option<(&str, Target)> {
    let raw = subject(text.trim().trim_end_matches(['。', '！', '!']))?;
    let goal = target(raw, handoff::parse(text).is_some())?;
    Some((raw, goal))
}

// Only history and previous focus are absent from the model's pane snapshot.
pub(in crate::ui::controller) fn needs_history(text: &str) -> bool {
    matches!(parse(text), Some((_, Target::Previous | Target::Topic {history_only:true, ..})))
}

pub(in crate::ui::controller) fn recognized(text: &str) -> bool {
    parse(text).is_some() || handoff::parse(text).is_some()
}

fn unique(ids: &[PaneId]) -> Result<Option<PaneId>> {
    match ids {
        [] => Ok(None),
        [id] => Ok(Some(*id)),
        _ => bail!("匹配多个面板，请指定标题或编号"),
    }
}

fn titles(reg: &PaneRegistry, key: &str, kind: Option<AgentKind>) -> Result<Option<PaneId>> {
    let mut exact = vec![];
    let mut partial = vec![];
    for r in reg.iter().filter(|r| kind.is_none_or(|k| r.agent == k)) {
        let t = normalized(r.display_title());
        if t == key {
            exact.push(r.id)
        } else if t.contains(key) {
            partial.push(r.id)
        }
    }
    unique(if exact.is_empty() { &partial } else { &exact })
}

fn recent(
    reg: &PaneRegistry,
    key: &str,
    kind: Option<AgentKind>,
) -> Result<(PaneId, AgentProcessBinding)> {
    let mut found = None;
    for r in reg.iter().filter(|r| r.pid.is_some()) {
        let Ok(binding) = handoff::binding(r) else {
            continue;
        };
        if kind.is_some() && binding.agent != kind {
            continue;
        }
        let Ok(reference) = history::Reference::capture(&binding) else {
            continue;
        };
        let Ok(page) = history::read(
            &[reference],
            serde_json::json!({"op":"session_read","limit":12}),
        ) else {
            continue;
        };
        if page["messages"].as_array().is_some_and(|rows| {
            rows.iter().any(|v| {
                v["text"]
                    .as_str()
                    .is_some_and(|s| normalized(s).contains(key))
            })
        }) {
            ensure!(found.is_none(), "最近对话匹配多个面板，请指定编号");
            found = Some((r.id, binding));
        }
    }
    found.context("当前工程没有匹配的可读对话，请指定面板")
}

pub(in crate::ui::controller) struct Search {
    text: String,
    raw: String,
    project: String,
    layout: LayoutTree,
    result: Result<(PaneId, AgentProcessBinding)>,
}

impl CockpitApp {
    fn reference_error(&mut self, err: anyhow::Error, subject: &str) {
        self.dock_status("rejected");
        self.dock_queue.clear();
        let message = err.to_string();
        if message.contains("多个") {
            self.clarify_pane(subject);
        }
        self.show_toast(&message, 0xDB6D28);
    }

    pub(in crate::ui::controller) fn route_reference(&mut self, text: &str) -> bool {
        let Some((raw, goal)) = parse(text) else {
            return false;
        };
        let result = (|| -> Result<()> {
            ensure!(
                ![
                    "不要",
                    "不用",
                    "别",
                    "如果",
                    "取消",
                    "假如",
                    "为什么",
                    "怎么",
                    "？",
                    "?",
                    "能不能先不"
                ]
                .iter()
                .any(|s| text.contains(s)),
                "未执行操作"
            );
            let id = match goal {
                Target::Current => self.layout.focused,
                Target::Id(id) => {
                    ensure!(self.layout.contains(id), "面板不在当前工程");
                    id
                }
                Target::Agent(agent) => {
                    let ids: Vec<_> = self
                        .scoped_registry()
                        .iter()
                        .filter(|r| r.agent == agent)
                        .map(|r| r.id)
                        .collect();
                    let id = unique(&ids)?.context("当前工程没有这种助手")?;
                    if handoff::parse(text).is_some() {
                        ensure!(
                            handoff::binding(self.registry.get(id).context("面板已关闭")?)?.agent
                                == Some(agent),
                            "来源已变化"
                        );
                    }
                    id
                }
                Target::State(label) => {
                    let steps = crate::ui::panel_plan::contextual(
                        &format!("聚焦{label}"),
                        &self.layout,
                        &self.scoped_registry(),
                    )
                    .map_err(anyhow::Error::msg)?
                    .context("请明确指定助手状态")?;
                    let [ModelIntent::Ui {
                        pane,
                        op: UiOp::Focus,
                        ..
                    }] = steps.as_slice()
                    else {
                        bail!("请明确指定助手状态")
                    };
                    PaneId::parse(pane).context("找不到匹配的面板")?
                }
                Target::Previous => self
                    .layout
                    .previous_focus()
                    .context("当前工程没有上一个面板")?,
                Target::Topic {
                    key,
                    kind,
                    history_only,
                    title_only,
                } => {
                    ensure!(!key.is_empty(), "请提供要查找的内容");
                    let scope = self.scoped_registry();
                    let hit = if history_only {
                        None
                    } else {
                        titles(&scope, &key, kind)?
                    };
                    if let Some(id) = hit {
                        id
                    } else {
                        ensure!(!title_only, "当前工程没有匹配的标题");
                        ensure!(key.chars().count() >= 2, "请提供更具体的内容或编号");
                        let tx = self.async_tx.clone();
                        let proxy = self.proxy.clone();
                        let layout = self.layout.clone();
                        let project = self.ui.projects.current.clone();
                        let text = text.to_owned();
                        let raw = raw.to_owned();
                        std::thread::Builder::new()
                            .name("nlsh-topic".into())
                            .spawn(move || {
                                let result = recent(&scope, &key, kind);
                                let _ = tx.send(AsyncResult::Topic(Search {
                                    text,
                                    raw,
                                    layout,
                                    project,
                                    result,
                                }));
                                let _ = proxy.send_event(UserEvent::Wake);
                            })?;
                        self.ui.inferring = true;
                        return Ok(());
                    }
                }
            };
            self.dispatch_dock_input(text.replacen(raw, &id.to_string(), 1), InputMode::ForceNl);
            Ok(())
        })();
        if let Err(e) = result {
            self.reference_error(e, raw);
        }
        true
    }

    pub(in crate::ui::controller) fn finish_reference(&mut self, search: Search) {
        self.ui.inferring = false;
        if !std::mem::take(&mut self.discard_inference) {
            let result = (|| -> Result<()> {
                let (id, binding) = search.result?;
                ensure!(
                    self.ui.projects.current == search.project
                        && self.layout.root == search.layout.root
                        && self.layout.floating == search.layout.floating
                        && self.layout.hidden == search.layout.hidden
                        && self.layout.focused == search.layout.focused
                        && self.layout.zoomed == search.layout.zoomed
                        && self.layout.contains(id)
                        && self.ui.projects.editor.is_none()
                        && self.ui.picker.is_none()
                        && self.ui.projects.selected.is_none(),
                    "布局或焦点已变化，已取消操作"
                );
                ensure!(
                    handoff::binding(self.registry.get(id).context("面板已关闭")?)? == binding,
                    "对话已切换，已取消操作"
                );
                self.dispatch_dock_input(
                    search.text.replacen(&search.raw, &id.to_string(), 1),
                    InputMode::ForceNl,
                );
                Ok(())
            })();
            if let Err(e) = result {
                self.reference_error(e, &search.raw);
            }
        }
        self.feedback_finish();
        self.advance_dock_queue();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_and_named_conversations() {
        for t in [
            "把本次聚焦的对话交给 Codex",
            "最大化当前会话",
            "把这段对话往左移",
        ] {
            assert_eq!(parse(t).unwrap().1, Target::Current, "{t}");
        }
        for t in [
            "切回刚才那个",
            "把上一个对话交给派",
            "让 Claude 接手刚才聚焦的对话",
        ] {
            assert_eq!(parse(t).unwrap().1, Target::Previous, "{t}");
        }
        for t in [
            "调出报错的那个",
            "放大等我确认的那个",
            "切到p2",
            "新开一个终端",
            "交给 Claude",
            "把 Pi 交给 Codex",
        ] {
            assert_eq!(parse(t), None, "{t}");
        }
    }
    #[test]
    fn explicit_reference_beats_focus() {
        assert_eq!(parse("把p2的会话交给派").unwrap().1, Target::Id(PaneId(2)));
        assert_eq!(
            parse("放大 Codex 的对话").unwrap().1,
            Target::Agent(AgentKind::Codex)
        );
        assert_eq!(
            parse("把等我确认的那个交给派").unwrap().1,
            Target::State("等我确认的那个".into())
        );
    }

    #[test]
    fn topic_and_agent_disambiguation() {
        for (t, key, kind, history_only, title_only) in [
            (
                "把正在处理登录超时的那个 Codex 最大化",
                "登录超时",
                Some(AgentKind::Codex),
                false,
                false,
            ),
            (
                "把之前聊过 Git 冲突的那个交给派",
                "git冲突",
                None,
                true,
                false,
            ),
            (
                "切到标题是「修复登录」的对话",
                "修复登录",
                None,
                false,
                true,
            ),
            ("把排查超时的对话隐藏", "超时", None, false, false),
        ] {
            assert_eq!(
                parse(t).unwrap().1,
                Target::Topic {
                    key: key.into(),
                    kind,
                    history_only,
                    title_only
                },
                "{t}"
            );
        }
        let mut reg = PaneRegistry::new();
        for (id, agent, title) in [
            (1, AgentKind::Pi, "Git 冲突"),
            (2, AgentKind::Codex, "修复 Git 冲突"),
        ] {
            let mut r = PaneRecord::new(PaneId(id), String::new());
            r.agent = agent;
            r.manual_title = Some(title.into());
            reg.insert(r);
        }
        assert_eq!(titles(&reg, "git冲突", None).unwrap(), Some(PaneId(1)));
        assert!(titles(&reg, "冲突", None).is_err());
        assert_eq!(
            titles(&reg, "冲突", Some(AgentKind::Codex)).unwrap(),
            Some(PaneId(2))
        );
        assert_eq!(titles(&reg, "未知", None).unwrap(), None);
    }
}
