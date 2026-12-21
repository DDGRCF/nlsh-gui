//! Resolve against a snapshot, then validate every transition before touching the PTYs.
pub(super) mod panel_commands;
use panel_commands::{mentions_agent, parse, title_action};
use nlsh_core::{AgentKind, Dir, ModelIntent as Intent, PaneId, Region, SpawnLayout, UiOp};
use nlsh_layout::{LayoutTree, PaneRegistry};
use std::collections::VecDeque;

pub(super) mod semantic;

const LIMIT: usize = 8;
fn ui(op: UiOp, pane: String) -> Intent {
    Intent::Ui {
        pane,
        op,
        target: None,
        dir: None,
        region: None,
        step: None,
    }
}
fn has(t: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| t.contains(k))
}
// Check the entire request before resolving any step. A cancellation can
// follow the command it refers to, including after a clause separator.
fn withdrawn_request(text: &str) -> bool {
    let action = has(text, &[
        "启动", "创建", "新建", "新开", "打开", "开启", "开个", "开一个",
        "关闭", "关掉", "隐藏", "藏起来", "切到", "切换", "放大", "最大化",
    ]);
    if action && has(text, &["干嘛要", "为什么要", "不是说要", "不是要", "别在", "不要在",
        "别新建", "别创建", "别启动", "别打开", "别关闭", "别切到"]) {
        return true;
    }
    let reference = has(text, &["操作", "请求", "这步", "指令", "命令"]);
    if !(action || reference) {
        return false;
    }
    // Unmute and restore are commands in their own right, including in a sequence.
    ["取消", "撤销", "撤了", "收回", "作废"].iter().any(|word| {
        text.match_indices(*word).any(|(i, w)| {
            let rest = text[i + w.len()..].trim_start();
            !["静音", "通知静音", "免打扰", "最大化", "全屏", "放大", "隐藏"]
                .iter().any(|op| rest.starts_with(op))
        })
    })
}

fn explicit_current(text: &str) -> bool {
    has(text, &["原地", "替换", "当前面板里", "就在这里"])
}
pub(super) fn named(t: &str) -> Vec<AgentKind> {
    AgentKind::all_agents().iter().copied().chain(std::iter::once(AgentKind::Shell))
        .filter(|a| mentions_agent(t, *a))
        .collect()
}

fn resolve(t: &str, tree: &LayoutTree, reg: &PaneRegistry) -> Result<Option<String>, String> {
    let explicit: Vec<_> = t
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(PaneId::parse)
        .collect();
    if let [p] = explicit.as_slice() {
        if !tree.contains(*p) {
            return Err(format!("找不到面板 {p}"));
        }
        return Ok(Some(p.to_string()));
    }
    if explicit.len() > 1 {
        return Ok(None);
    }
    if named(t).is_empty() && has(t, &["刚才", "上一个", "之前那个"]) {
        return tree
            .previous_focus()
            .map(|id| Some(id.to_string()))
            .ok_or("没有上一个面板".into());
    }
    if named(t).is_empty() && has(t, &["当前", "这个面板", "它"]) {
        return Ok(Some("cur".into()));
    }
    let names = named(t);
    if names.is_empty() {
        let hits = reg
            .iter()
            .filter(|r| {
                tree.contains(r.id) && r.display_title().chars().count() >= 2
                    && t.contains(&r.display_title().to_ascii_lowercase())
            })
            .collect::<Vec<_>>();
        match hits.as_slice() {
            [one] => return Ok(Some(one.id.to_string())),
            [] => {}
            _ => return Err("标题匹配多个面板，请指定编号".into()),
        }
    }
    if let [agent] = names.as_slice() {
        let mut ids = reg
            .iter()
            .filter(|r| r.agent == *agent && tree.contains(r.id)
                && !matches!(r.activity, nlsh_core::AgentActivity::Exited(_)))
            .map(|r| r.id)
            .collect::<Vec<_>>();
        if has(t, &["当前的", "当前这个", "当前这格", "正在用的"]) {
            ids.retain(|p| *p == tree.focused);
        }
        if has(t, &["隐藏的"]) || (ids.len() > 1 && has(t, &["调出", "唤回"])
            && ids.iter().any(|p| tree.hidden.contains(p))) {
            ids.retain(|p| tree.hidden.contains(p));
        }
        if ids.len() > 1 {
            let rects = tree.all_rects();
            if has(t, &["左边", "右边", "上面", "下面"]) && !has(t, &["移", "挪", "放到"])
            {
                let score = |p: &PaneId| {
                    rects.get(p).map(|r| {
                        let (x, y) = r.center();
                        if t.contains("左边") {
                            1. - x
                        } else if t.contains("右边") {
                            x
                        } else if t.contains("上面") {
                            1. - y
                        } else {
                            y
                        }
                    })
                };
                let best = ids.iter().filter_map(score).fold(0.5, f32::max);
                ids.retain(|p| score(p).is_some_and(|v| v > 0.5 && (v - best).abs() < 0.0001));
            }
        }
        ids.sort_by_key(|p| p.0);
        return match ids.as_slice() {
            [] => Err(format!("没有找到 {} 面板", agent.display_name())),
            [id] => Ok(Some(id.to_string())),
            _ => Err(format!(
                "有多个 {}，请指定 {}",
                agent.display_name(),
                ids.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" / ")
            )),
        };
    }
    Ok(None)
}

// “打开一个 Pi” launches. “打开 Pi 那一格” refers to a live pane,
// even if the pane is hidden or the requested target no longer exists.
fn opens_existing(t: &str) -> bool {
    let Some((_, object)) = t.split_once("打开") else { return false };
    let object = object.trim();
    if has(object, &["新建", "新的", "新开", "新终端", "新面板"]) {
        return false;
    }
    has(object, &["那格", "那一格", "那个面板", "那个窗口", "那扇", "那一页",
                  "这个面板", "这格", "已有的", "原来的", "之前的", "隐藏的", "现有的"])
        || object.split(|c: char| !c.is_ascii_alphanumeric()).any(|s| PaneId::parse(s).is_some())
}

mod local;
use local::{bind_quotes, clauses};
pub(super) use local::{contextual, floating_request, local};

// Qwen supplies the ordered actions. Validate their references and privileges
// against the same snapshot without inferring steps from punctuation.
fn ground(
    text: &str,
    steps: &[Intent],
    tree: &LayoutTree,
    reg: &PaneRegistry,
) -> Result<(), String> {
    let ids: Vec<_> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(PaneId::parse)
        .collect();
    let mut referenced = Vec::new();
    let mut preview = tree.clone();
    let phrases = clauses(text);
    let first = phrases.split(['，', ',', '再', '、', '；', ';'])
        .map(str::trim).find(|p| !p.is_empty()).unwrap_or(text);
    for (index, step) in steps.iter().enumerate() {
        let actual = |p: &str| {
            if p == "cur" {
                Some(preview.focused)
            } else {
                PaneId::parse(p)
            }
        };
        match step {
            Intent::Ui {
                pane, op, target, ..
            } => {
                let id = actual(pane).ok_or("无效的面板编号")?;
                referenced.push(id);
                if let Some(other) = target.as_deref().and_then(actual) {
                    referenced.push(other);
                }
                if *op == UiOp::Close {
                    if (!ids.is_empty() && ids.as_slice() != [id])
                        || !has(text, &["关掉", "关闭", "关了", "close"])
                        || (id != preview.focused
                            && !ids.contains(&id)
                            && resolve(text, &preview, reg)? != Some(id.to_string()))
                    {
                        return Err("请明确指定要关闭的面板".into());
                    }
                }
                let request = if steps.len() == 1 { text } else { first };
                if index == 0
                    && target.is_none()
                    && ids.is_empty()
                    && matches!(
                        op,
                        UiOp::Close
                            | UiOp::Hide
                            | UiOp::Focus
                            | UiOp::Float | UiOp::Tile | UiOp::Zoom
                            | UiOp::Show
                            | UiOp::Dock
                    )
                    && named(request).len() == 1
                    && (steps.len() == 1 || opens_existing(request)
                        || has(request, &["切到", "切换到", "聚焦", "切回"]))
                {
                    if let Some(expected) = resolve(request, &preview, reg)? {
                        if actual(&expected) != Some(id) {
                            return Err("目标助手与指定面板不一致".into());
                        }
                    }
                }
            }
            Intent::Spawn {
                target,
                layout,
                agent,
                ..
            } => {
                if agent.is_agent() && !mentions_agent(text, *agent) {
                    return Err("助手与请求不一致".into());
                }
                // Do not turn an explicit focus request into a new process.
                if index == 0
                    && (opens_existing(first)
                        || has(first, &["切到", "切换到", "聚焦", "切回", "回到", "调出", "唤回"]))
                {
                    return Err("切换面板不会启动新进程".into());
                }
                let anchor = actual(target.as_deref().unwrap_or("cur")).ok_or("无效的目标面板")?;
                if anchor != preview.focused
                    && !ids.contains(&anchor)
                    && resolve(text, &preview, reg)? != Some(anchor.to_string())
                {
                    return Err("请明确指定新面板的位置".into());
                }
                if *layout == SpawnLayout::Current
                    && ((!ids.is_empty() && ids.as_slice() != [anchor])
                        || !explicit_current(text)
                        || has(text, &["保留", "不要", "别替换"]))
                {
                    return Err("原地启动需要明确指定".into());
                }
                referenced.push(anchor);
            }
            _ => return Err("不支持的面板操作".into()),
        }
        simulate(&mut preview, step)?;
    }
    if ids.iter().any(|p| !referenced.contains(p)) {
        return Err("推理目标和指定面板不一致".into());
    }
    Ok(())
}

pub(super) fn simulate(tree: &mut LayoutTree, step: &Intent) -> Result<(), String> {
    step.validate().map_err(|e| e.to_string())?;
    let id = |p: &str| {
        if p == "cur" {
            Ok(tree.focused)
        } else {
            PaneId::parse(p)
                .filter(|id| tree.contains(*id))
                .ok_or_else(|| format!("面板 {p} 不存在"))
        }
    };
    match step {
        Intent::Ui {
            pane,
            op,
            target,
            region,
            dir,
            step,
        } => {
            let p = id(pane)?;
            let tgt = target.as_deref().map(id).transpose()?;
            if Some(p) == tgt {
                return Err("请指定两个不同的面板".into());
            }
            tree.apply_ui(p, *op, tgt, *region, *dir, *step)
                .map_err(|e| e.to_string())?;
        }
        Intent::Spawn {
            layout,
            dir,
            region,
            target,
            cwd: None,
            mode: None,
            task: None,
            ..
        } => {
            let target = target.as_deref().map(id).transpose()?;
            tree.apply_spawn(*layout, *dir, *region, target);
        }
        _ => return Err("只支持界面操作，请在终端输入命令".into()),
    }
    if tree.pane_count() > 32
        && matches!(
            step,
            Intent::Spawn { .. }
                | Intent::Ui {
                    op: UiOp::Split,
                    ..
                }
        )
    {
        return Err("面板过多，已停止创建".into());
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
pub(super) enum Phase {
    Ready,
    Applying,
    Confirming,
    Done,
    Failed,
}
pub(super) struct Plan {
    pub phase: Phase,
    pub pending: VecDeque<Intent>,
}
impl Plan {
    pub fn check(layout: &LayoutTree, steps: Vec<Intent>, raw: &str) -> Result<Self, String> {
        if !(1..=LIMIT).contains(&steps.len()) {
            return Err("操作数量超出范围".into());
        }
        let mut tree = layout.clone();
        for (i, s) in steps.iter().enumerate() {
            if let Intent::Spawn { agent, layout, .. } = s {
                if agent.is_agent() && !mentions_agent(raw, *agent) {
                    return Err("未指定要启动的助手".into());
                }
                if *layout == SpawnLayout::Current
                    && !explicit_current(raw) && !raw.contains("这个位置")
                {
                    return Err("原地启动需要明确指定".into());
                }
            }
            if matches!(
                s,
                Intent::Ui {
                    op: UiOp::Close,
                    ..
                }
            ) && !has(raw, &["关", "close", "关闭"])
            {
                return Err("没有明确要求关闭".into());
            }
            if i + 1 < steps.len()
                && matches!(
                    s,
                    Intent::Ui {
                        op: UiOp::Close,
                        ..
                    } | Intent::Spawn {
                        layout: SpawnLayout::Current,
                        ..
                    }
                )
            {
                return Err("关闭或原地替换请放在最后一步".into());
            }
            simulate(&mut tree, s)?;
        }
        Ok(Self {
            phase: Phase::Ready,
            pending: steps.into(),
        })
    }
    pub fn next(&mut self) -> Option<Intent> {
        if !matches!(self.phase, Phase::Ready | Phase::Applying) {
            return None;
        }
        let step = self.pending.pop_front();
        self.phase = match &step {
            None => Phase::Done,
            Some(Intent::Ui {
                op: UiOp::Close, ..
            }) => Phase::Confirming,
            _ => Phase::Applying,
        };
        step
    }
    pub fn fail(&mut self) {
        self.pending.clear();
        self.phase = Phase::Failed;
    }
}


#[cfg(test)]
mod tests;
#[cfg(test)]
mod replay;
