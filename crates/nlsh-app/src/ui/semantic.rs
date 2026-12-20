//! Bind a single semantic intent against the live project. Never query terminal text.
use super::*;
use nlsh_core::{protocol::PaneState, AgentActivity};

pub(crate) fn bind(
    intent: Intent,
    tree: &LayoutTree,
    reg: &PaneRegistry,
) -> Result<Intent, String> {
    intent.validate().map_err(|e| e.to_string())?;
    let scoped = reg.iter().filter(|r| {
        tree.contains(r.id) && r.agent.is_agent() && !matches!(r.activity, AgentActivity::Exited(_))
    });
    match intent {
        Intent::Ensure { agent } => {
            let ids: Vec<_> = scoped.filter(|r| r.agent == agent).map(|r| r.id).collect();
            match ids.as_slice() {
                [] => Ok(Intent::Spawn {
                    agent,
                    layout: SpawnLayout::Split,
                    dir: Some(Dir::Right),
                    region: None,
                    target: None,
                    cwd: None,
                    mode: None,
                    task: None,
                }),
                [id] => Ok(ui(UiOp::Focus, id.to_string())),
                _ if ids.contains(&tree.focused) => Ok(ui(UiOp::Focus, tree.focused.to_string())),
                _ => Err("有多个匹配面板，请指定编号".into()),
            }
        }
        Intent::Select { agent, state, op } => {
            let mut ids = scoped.filter(|r| {
                agent.is_none_or(|a| r.agent == a)
                    && matches!(
                        (state, r.activity),
                        (PaneState::Confirm, AgentActivity::WaitingConfirm)
                            | (PaneState::Question, AgentActivity::WaitingInput)
                            | (PaneState::Thinking, AgentActivity::Thinking)
                            | (
                                PaneState::Tool,
                                AgentActivity::Running | AgentActivity::ToolRunning
                            )
                            | (PaneState::Error, AgentActivity::Error)
                            | (PaneState::Idle, AgentActivity::Idle)
                    )
            });
            let id = ids.next().ok_or("没有符合状态的面板")?.id;
            if ids.next().is_some() {
                return Err("多个面板符合状态，请指定编号".into());
            }
            Ok(ui(op, id.to_string()))
        }
        Intent::Clarify { .. } => Err("有多个匹配面板，请指定编号".into()),
        _ => Ok(intent),
    }
}

fn state_words(state: PaneState) -> &'static [&'static str] {
    match state {
        PaneState::Confirm => &["确认", "批准", "点头", "审批", "授权"],
        PaneState::Question => &[
            "等输入",
            "等待输入",
            "等我回答",
            "等回复",
            "等我回复",
            "等我输入",
        ],
        PaneState::Thinking => &["思考", "推理中"],
        PaneState::Tool => &["执行工具", "调用工具", "跑工具"],
        PaneState::Error => &["出错", "报错", "失败", "错误"],
        PaneState::Idle => &["空闲", "闲着"],
    }
}

// Distinguish an actual choice of branches from a request for two actions.
fn branches(t: &str) -> Option<(&str, &str)> {
    [
        "否则",
        "没有就",
        "没有的话",
        "没有则",
        "没有再",
        "不在就",
        "找不到就",
        "不然就",
    ]
    .iter()
    .find_map(|sep| t.split_once(sep))
}

pub(super) fn conditional(t: &str) -> bool {
    branches(t).is_some()
}

// 只校验模型选中的单步动作，不从否定句推导替代动作。
fn confirmed_clause<'a>(
    text: &'a str,
    intent: &Intent,
    tree: &LayoutTree,
    reg: &PaneRegistry,
) -> Result<&'a str, String> {
    if (text.trim_end_matches(['。', '！', '!', ' ']).ends_with("取消")
        && !(matches!(intent, Intent::Ui { op: UiOp::Unmute, .. }) && has(text, &["静音", "免打扰"])))
        || has(text, &["接手", "交接给", "转交给", "接过去", "工作给"])
    {
        return Err("未执行面板操作".into());
    }
    let Some((before, after)) = text.split_once(['，', ',', '；', ';']) else { return Ok(text) };
    let before = before.trim_start_matches(['先', '请', ' ']);
    if !["别", "不要", "不用", "不需要", "不是"].iter().any(|s| before.starts_with(s)) {
        return Ok(text);
    }
    let after = after.trim();
    if after.contains(['不', '别', '？', '?', '吗']) || has(after, &["取消", "撤销", "打住"]) {
        return Err("请求已取消".into());
    }
    match intent {
        Intent::Ui { op, pane, .. } => {
            let explicit = match op {
                UiOp::Focus => has(after, &["切", "选", "聚焦", "焦点", "放到前面", "改看", "换成", "回到"]),
                UiOp::Zoom => has(after, &["放大", "最大化"]),
                UiOp::Hide => after.contains("隐藏"),
                _ => false,
            };
            if !explicit { return Err("请明确要执行的操作".into()); }
            let target = if after.contains('它') { before } else { after };
            let id = resolve(target, tree, reg)?.ok_or("请明确指定面板")?;
            if id != *pane && !(pane == "cur" && id == tree.focused.to_string()) {
                return Err("目标面板不一致".into());
            }
        }
        Intent::Spawn { layout: SpawnLayout::Split, agent, .. }
            if named(after) == [*agent] && has(after, &["开个", "开一个", "新开", "另开", "起个", "另起"]) => {}
        _ => return Err("请明确要执行的操作".into()),
    }
    Ok(after)
}

pub(crate) fn model_steps(
    intent: Intent,
    raw: &str,
    tree: &LayoutTree,
    reg: &PaneRegistry,
) -> Result<Vec<Intent>, String> {
    intent.validate().map_err(|e| e.to_string())?;
    let bound = bind_quotes(&raw.to_ascii_lowercase(), reg)?;
    let text = confirmed_clause(&bound, &intent, tree, reg)?;
    let agents = named(text);
    if has(
        text,
        &[
            "不要",
            "别动",
            "不许",
            "禁止",
            "不用",
            "撤回",
            "取消操作",
            "怎么",
            "为什么",
            "假设",
            "假如",
            "说错",
            "算了",
            "先不",
            "没让",
            "不想",
            "别再",
            "别关",
            "别开",
            "别把",
            "别隐藏",
            "别执行",
        ],
    ) || withdrawn_request(text) || text.trim().starts_with('别')
    {
        return Err("未执行操作".into());
    }
    match &intent {
        Intent::Ensure { agent } => {
            let (_, absent) = branches(text).ok_or("未明确允许新建")?;
            if agents != [*agent]
                || !has(absent, &["开", "启动", "新建", "另起"])
                || has(absent, &["不开", "不启动", "不新建", "不再", "不必"])
                || has(text, &["关闭", "替换", "原地", "吗", "？", "?"])
            {
                return Err("未确认复用或新开的条件".into());
            }
            Ok(vec![bind(intent, tree, reg)?])
        }
        Intent::Select { agent, state, .. } => {
            // Reject an explicit contradiction, but allow paraphrases unknown to this client.
            let contradicted = [
                PaneState::Confirm,
                PaneState::Question,
                PaneState::Thinking,
                PaneState::Tool,
                PaneState::Error,
                PaneState::Idle,
            ]
            .iter()
            .any(|s| s != state && has(text, state_words(*s)));
            if contradicted || agents.as_slice() != agent.as_slice() || conditional(text) {
                return Err("请确认面板状态或助手".into());
            }
            Ok(vec![bind(intent, tree, reg)?])
        }
        Intent::Clarify { .. } => Err("有多个匹配面板，请指定编号".into()),
        _ => {
            if conditional(text) {
                return Err("条件未能明确解析，未执行操作".into());
            }
            let mut steps = match intent {
                Intent::Seq { steps } => steps,
                step => vec![step],
            };
            if text == bound { check_launch_defaults(&mut steps, text, tree, reg); }
            ground(text, &steps, tree, reg)?;
            Ok(steps)
        }
    }
}

// Only repair a plain launch if the local parser independently identifies
// the same agent. Never infer a replacement or append destructive actions.
fn check_launch_defaults(
    steps: &mut Vec<Intent>,
    text: &str,
    tree: &LayoutTree,
    reg: &PaneRegistry,
) {
    let [Intent::Spawn {
        agent, layout, target: None, cwd: None, mode: None, task: None, ..
    }] = steps.as_slice() else { return };
    let implicit_current = *layout == SpawnLayout::Current && !explicit_current(text);
    if !agent.is_agent() || *layout == SpawnLayout::Current && !implicit_current {
        return;
    }
    let Ok(Some(parsed)) = local(text, tree, reg) else { return };
    let [Intent::Spawn {
        agent: other, layout: SpawnLayout::Split | SpawnLayout::Stack, ..
    }, rest @ ..] = parsed.as_slice() else { return };
    if agent != other || named(text) != [*agent] {
        return;
    }
    if implicit_current {
        steps[0] = parsed[0].clone();
    }
    // The offline planner may use either cur or the simulated new pane ID.
    if let [Intent::Ui { op: UiOp::Zoom, pane, .. }] = rest {
        let mut preview = tree.clone();
        if simulate(&mut preview, &steps[0]).is_ok()
            && (pane == "cur" || PaneId::parse(pane) == Some(preview.focused))
        {
            steps.push(ui(UiOp::Zoom, "cur".into()));
        }
    }
}
