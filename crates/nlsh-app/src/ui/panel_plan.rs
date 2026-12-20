//! Resolve against a snapshot, then validate every transition before touching the PTYs.
use super::panel_commands::{mentions_agent, parse, title_action};
use nlsh_core::{AgentKind, Dir, ModelIntent as Intent, PaneId, Region, SpawnLayout, UiOp};
use nlsh_layout::{LayoutTree, PaneRegistry};
use std::collections::VecDeque;

#[path = "semantic.rs"]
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

fn phrase(t: &str, tree: &LayoutTree, reg: &PaneRegistry) -> Result<Option<Intent>, String> {
    use UiOp::*;
    let t = t.trim().trim_start_matches(['先', '再']).trim();
    let t = t
        .trim_start_matches("嗯")
        .trim_start_matches("那个")
        .trim_start_matches("请")
        .trim_start_matches("帮我")
        .trim_start_matches("麻烦")
        .trim();
    if has(
        t,
        &[
            "等我确认",
            "等我点头",
            "等我批准",
            "等待确认",
            "出错",
            "报错",
        ],
    ) && has(t, &["放大", "切", "前台", "聚焦", "最大化", "调出"])
    {
        return Ok(None);
    }
    if has(
        t,
        &[
            "等我确认",
            "等着我确认",
            "等我批准",
            "需要我确认",
            "未读消息",
            "未读提醒",
        ],
    ) {
        return Ok(Some(ui(Notices, "cur".into())));
    }
    if let Some(mut steps) = parse(t, tree) {
        if steps.len() == 1 {
            return Ok(steps.pop());
        }
    }
    let pair_text = t.trim_start_matches("交换").trim_start_matches("互换");
    let swap = if pair_text != t {
        pair_text
            .trim_end_matches("的位置")
            .trim_end_matches("位置")
            .split_once(['和', '跟', '与'])
    } else {
        None
    };
    if let Some((a, b)) = [
        "的位置换一下",
        "位置互换",
        "换一下位置",
        "交换位置",
        "互换位置",
        "对调",
        "交换",
        "换个位置",
        "换位置",
    ]
    .iter()
    .find_map(|suffix| {
        t.strip_suffix(suffix)
            .and_then(|pair| pair.split_once(['和', '跟', '与']))
    })
    .or(swap)
    .or_else(|| t.split_once("堆叠到"))
    {
        let pane = resolve(a, tree, reg)?.ok_or("请指定第一个面板")?;
        let target = resolve(b, tree, reg)?.ok_or("请指定另一个面板")?;
        let op = if t.contains("堆叠到") { Stack } else { Swap };
        return Ok(Some(Intent::Ui {
            op,
            pane,
            target: Some(target),
            dir: None,
            region: None,
            step: None,
        }));
    }
    // Unquoted full titles may themselves contain UI words (e.g. 侧栏动画).
    // Only bind explicit target phrases. Never guess a destructive action.
    let normalized;
    let mut titles = reg.iter().filter_map(|record| {
        let title = record.display_title().to_ascii_lowercase();
        (title.chars().count() >= 4
            && t.contains(&title)
            && !has(
                &title,
                &[
                    "打开",
                    "关闭",
                    "最大化",
                    "最小化",
                    "隐藏",
                    "收起",
                    "展开",
                    "切到",
                ],
            ))
        .then_some((title, record.id))
    });
    let t = if let Some((title, pane)) = titles.next().filter(|_| {
        has(
            t,
            &[
                "隐藏",
                "调出",
                "叫回",
                "调回",
                "挪到",
                "移到",
                "切到",
                "最大化",
                "关掉",
                "关闭",
                "放大",
            ],
        ) && !has(t, &["启动", "原地", "新开", "创建", "新建"])
    }) {
        if titles.next().is_some() {
            return Err("标题匹配多个面板，请指定编号".into());
        }
        normalized = t.replace(&title, &pane.to_string());
        normalized.as_str()
    } else {
        t
    };
    if matches!(t, "上一层" | "下一层" | "切到上一层" | "切到下一层" | "堆叠上一页" | "堆叠下一页") {
        let snap = tree.snapshot();
        let sb = snap.stack_bars.iter().find(|s| s.panes.contains(&tree.focused))
            .ok_or("当前没有展开的堆叠组")?;
        let n = sb.panes.len();
        let delta = if t.contains('上') { n - 1 } else { 1 };
        return Ok(Some(ui(Focus, sb.panes[(sb.active_idx + delta) % n].to_string())));
    }
    let view = if has(t, &["递进分屏", "递进布局", "螺旋布局", "默认布局", "zellij布局"]) {
        Spiral
    } else if has(t, &["左主右从", "主从布局", "左大右小"]) {
        MainStack
    } else if has(t, &["均衡网格", "网格布局", "切到网格", "改成网格", "排成网格", "四宫格"]) {
        Grid
    } else if has(
        t,
        &[
            "等高行",
            "上下分布",
            "上下排",
            "上下布局",
            "上下分屏",
            "上下分离",
            "上下排列",
            "从上到下",
            "排成一列",
            "竖排",
        ],
    ) {
        Rows
    } else if has(
        t,
        &[
            "等宽列",
            "左右分布",
            "左右排",
            "左右布局",
            "左右分屏",
            "并排",
            "横着摆",
            "排成一排",
            "横排",
        ],
    ) {
        Columns
    } else if has(t, &["文件侧栏", "文件侧边栏", "文件面板"]) && has(t, &["打开", "展开", "显示", "查看"]) {
        Files
    } else if has(
        t,
        &[
            "侧边栏",
            "侧栏",
            "信息栏",
            "左边栏",
            "左边的信息",
            "左侧那栏",
        ],
    ) && !t.contains("终端")
    {
        if has(t, &["关闭", "关上", "关掉", "收起", "收一下", "藏", "折叠"]) {
            SidebarOff
        } else if has(t, &["开", "展开", "显示", "调出", "看", "叫出来"]) {
            SidebarOn
        } else {
            return Ok(None);
        }
    } else if has(t, &["通知", "免打扰", "消息中心", "取消静音", "撤销静音"]) {
        if has(t, &["全部已读", "全读", "已读", "读完"]) && !t.contains("未读") {
            ReadAll
        } else if has(
            t,
            &[
                "恢复通知",
                "解除免打扰",
                "关闭免打扰",
                "取消免打扰",
                "打开通知声音",
                "取消静音",
                "撤销静音",
                "撤销通知静音",
                "撤销免打扰",
                "解除通知静音",
                "通知静音解除",
                "取消通知静音",
                "解除静音",
                "恢复提醒",
            ],
        ) {
            Unmute
        } else if has(t, &["静音", "免打扰", "关闭通知"]) {
            Mute
        } else if has(t, &["打开", "看", "调出", "显示", "有", "通知中心"]) {
            Notices
        } else {
            return Ok(None);
        }
    } else if has(
        t,
        &[
            "git面板",
            "git变更面板",
            "git 变更面板",
            "源代码管理栏",
            "git改动",
            "git修改",
            "工作区差异",
            "看看改动",
            "文件改了",
            "文件动了",
            "文件变更",
            "文件有改动",
        ],
    ) {
        Git
    } else if has(
        t,
        &[
            "文件浏览",
            "打开目录",
            "文件列表",
            "目录栏",
            "左边的目录",
            "目录树",
            "看目录",
        ],
    ) {
        Files
    } else if has(t, &["面板列表", "面板选择器", "所有面板", "快速选择"]) {
        Picker
    } else if has(
        t,
        &[
            "取消最大化",
            "撤销最大化",
            "取消放大",
            "撤销放大",
            "取消全屏",
            "撤销全屏",
            "退出全屏",
            "还原布局",
            "恢复布局",
            "退出最大化",
        ],
    ) {
        Unzoom
    } else {
        Focus
    };
    if view != Focus {
        return Ok(Some(ui(view, "cur".into())));
    }
    let agents = named(t);
    if agents.len() > 1 {
        return Err("请指定操作对应的助手".into());
    }
    let recall = opens_existing(t);
    let launching = !recall && has(
        t,
        &[
            "启动",
            "开启",
            "创建",
            "新开",
            "开个",
            "开一个",
            "原地",
            "打开",
            "新建",
            "替换",
        ],
    ) && !has(t, &["最大化", "放大", "隐藏", "调出"]);
    if launching && (agents.len() == 1 || t.contains("终端") || t.ends_with("面板")) {
        let agent = agents.first().copied().unwrap_or(AgentKind::Shell);
        let layout = if (explicit_current(t) || t.contains("这个位置"))
            && agent.is_agent()
        {
            SpawnLayout::Current
        } else if has(t, &["标签", "堆叠"]) {
            SpawnLayout::Stack
        } else {
            SpawnLayout::Split
        };
        let dir = if has(t, &["下边", "下面", "下方", "往下", "向下", "底部", "底下"])
        {
            Dir::Down
        } else if has(t, &["上边", "上面", "上方", "往上", "向上", "顶部"]) {
            Dir::Up
        } else if t.contains('左') && !t.contains("侧边栏") {
            Dir::Left
        } else {
            Dir::Right
        };
        return Ok(Some(Intent::Spawn {
            layout,
            agent,
            target: None,
            dir: (layout == SpawnLayout::Split && (dir != Dir::Right || t.contains('右'))).then_some(dir),
            region: None,
            mode: None,
            cwd: None,
            task: None,
        }));
    }
    if agents.is_empty() && !t.contains("刚才") {
        if let Some(goal) = title_action(t, reg) {
            return goal.map(Some);
        }
    }
    let op = if has(
        t,
        &[
            "调回",
            "叫回",
            "找回来",
            "唤回",
            "调出",
            "叫出来",
            "显示隐藏",
            "取消隐藏",
            "撤销隐藏",
        ],
    ) {
        Show
    } else if has(t, &["最小化", "隐藏", "收起", "藏一下", "藏起", "收起来"]) {
        Hide
    } else if has(t, &["最大化", "放到最大", "放至最大", "拉到最大", "放大", "全屏", "铺满"]) {
        Zoom
    } else if has(t, &["调出", "唤回", "恢复", "显示", "叫回来", "叫出来"]) {
        Show
    } else if has(
        t,
        &[
            "往右",
            "往左",
            "往上",
            "往下",
            "移到",
            "挪",
            "放在",
            "放到",
            "移动到",
            "向右移",
            "向左移",
            "向上移",
            "向下移",
            "留给",
            "去最",
        ],
    ) {
        Dock
    } else if recall || has(
        t,
        &["切换到", "切到", "聚焦", "召唤", "找到", "回到", "切回"],
    ) {
        Focus
    } else if has(t, &["关闭", "关掉"]) {
        Close
    } else {
        return Ok(None);
    };
    let mut dest = resolve(t, tree, reg)?;
    if dest.is_none() && op == Show && tree.hidden.len() > 1 {
        return Err("有多个隐藏面板，请指定名称或编号".into());
    }
    if dest.is_none() && !agents.is_empty() {
        return Err("请明确指定一个面板".into());
    }
    if dest.is_none() && op == Dock {
        let query = t
            .trim_start_matches(['把', '将'])
            .split(['往', '向', '移', '挪', '放'])
            .next()
            .unwrap_or("")
            .trim();
        if !query.is_empty() {
            if let Some(res) = title_action(&format!("放大「{query}」"), reg) {
                if let Intent::Ui { pane, .. } = res? {
                    dest = Some(pane);
                }
            }
        }
    }
    if dest.is_none() && op == Show && tree.hidden.len() == 1 {
        dest = Some(tree.hidden[0].to_string());
    }
    if dest.is_none() && op == Show && t.contains("恢复") {
        return Ok(Some(ui(Unzoom, "cur".into())));
    }
    if dest.is_none()
        && !matches!(
            t,
            "放大" | "全屏" | "最小化" | "隐藏" | "关闭" | "调出" | "放大一点" | "最大化" | "放到最大" | "拉到最大"
        )
        && op != Dock
    {
        return Ok(None);
    }
    let mut intent = ui(op, dest.unwrap_or("cur".into()));
    if let Intent::Ui { region, .. } = &mut intent {
        if op == Dock {
            *region = Some(if t.contains('右') {
                Region::Right
            } else if t.contains('左') {
                Region::Left
            } else if t.contains('下') {
                Region::Bottom
            } else if t.contains('上') {
                Region::Top
            } else {
                return Ok(None);
            });
        }
    }
    Ok(Some(intent))
}

// Replace a quoted title before reading verbs and clause separators. A title
// such as “恢复会话” is a target, not a request to restore the layout.
fn bind_quotes(text: &str, reg: &PaneRegistry) -> Result<String, String> {
    let mut rest = text;
    let mut out = String::new();
    while let Some(i) = rest.find(['「', '“', '"']) {
        let open = rest[i..].chars().next().unwrap();
        let close = match open {
            '「' => '」',
            '“' => '”',
            _ => '"',
        };
        let (query, tail) = rest[i + open.len_utf8()..]
            .split_once(close)
            .ok_or("面板标题引号未闭合")?;
        let goal = title_action(&format!("放大「{query}」"), reg).ok_or("无法识别标题")??;
        let Intent::Ui { pane, .. } = goal else {
            return Err("无法识别标题".into());
        };
        out.push_str(&rest[..i]);
        out.push_str(&pane);
        rest = tail;
    }
    out.push_str(rest);
    Ok(out)
}

fn clauses(text: &str) -> String {
    let text = text
        // “右侧分屏再开个 Pi” supplies placement for one launch.
        .replace("分屏再开", "分屏开")
        .replace("分屏再创建", "分屏创建")
        .replace("然后", "，")
        .replace("接着", "，")
        .replace("之后", "，")
        .replace("最后", "，")
        .replace("接下来", "，")
        .replace("随后", "，");
    // Only split a connective if an action follows it. In particular,
    // “并排” and titles such as “合并冲突” must stay intact.
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        if matches!(c, '后' | '并')
            && i > 0
            && [
                "把",
                "将",
                "在",
                "最大化",
                "放大",
                "打开",
                "开启",
                "查看",
                "切到",
                "切换到",
                "展开",
                "收起",
                "静音",
                "通知",
                "解除",
                "调回",
                "调出",
                "关闭",
                "隐藏",
                "交换",
                "上下排列",
                "左右排列",
                "新开",
                "启动",
                "聚焦",
            ]
            .iter()
            .any(|verb| text[i + c.len_utf8()..].trim_start().starts_with(verb))
        {
            out.push('，');
        } else {
            out.push(c);
        }
    }
    out
}

// Resolve only complete, affirmative requests. Questions and compound instructions
// must never be reduced to just their "open" branch.
pub(super) fn contextual(
    text: &str,
    tree: &LayoutTree,
    reg: &PaneRegistry,
) -> Result<Option<Vec<Intent>>, String> {
    use nlsh_core::AgentActivity as A;
    let compact = text.replace([' ', '，', ','], "");
    let t = compact
        .trim_start_matches("麻烦")
        .trim_start_matches("请")
        .trim_start_matches("帮我");
    let cond = t.strip_prefix("如果").unwrap_or(t);
    // Normalize only complete alternatives. Never infer a launch from a question.
    let normalized;
    let cond = if let Some((name, tail)) = cond
        .strip_prefix("看看")
        .and_then(|v| v.split_once("在不在在就"))
    {
        normalized = format!("有{name}就{tail}");
        &normalized
    } else {
        cond
    };
    if let Some(body) = cond.strip_prefix('有') {
        for sep in [
            "的话直接回去",
            "就回去",
            "就切过去",
            "就切到它",
            "就调出来",
            "就聚焦它",
            "就切换过去",
            "就打开它",
            "就用它",
        ] {
            let Some((name, tail)) = body.split_once(sep) else {
                continue;
            };
            let Some(agent) = AgentKind::from_name(name) else {
                continue;
            };
            let Some(rest) = [
                "没有就",
                "没有则",
                "否则就",
                "否则",
                "没有的话就",
                "没有的话",
                "没有再",
                "不在就",
            ]
            .iter()
            .find_map(|s| tail.strip_prefix(s)) else {
                continue;
            };
            let Some(dest) = [
                "另起一个",
                "新开一个",
                "开一个",
                "新开",
                "开个",
                "新建一个",
                "启动一个",
                "新建",
                "启动",
            ]
            .iter()
            .find_map(|s| rest.strip_prefix(s)) else {
                continue;
            };
            if !dest.is_empty() && AgentKind::from_name(dest) != Some(agent) {
                return Err("请确认要启动的助手".into());
            }
            let intent = semantic::bind(Intent::Ensure { agent }, tree, reg)?;
            return Ok(Some(vec![intent]));
        }
    }
    // Object-first speech, e.g. “把等待确认的助手放大”.
    let reordered;
    let t = if let Some((subject, verb)) = [
        ("帮我切过去", "切到"),
        ("切过去", "切到"),
        ("调到前台", "聚焦"),
        ("放大", "放大"),
        ("最大化", "最大化"),
        ("调出来", "调出"),
    ]
    .iter()
    .find_map(|(suffix, verb)| t.strip_suffix(suffix).map(|v| (v, verb)))
    {
        let subject = subject.strip_prefix('把').unwrap_or(subject);
        let subject = subject.strip_prefix("卡在").unwrap_or(subject);
        reordered = format!("{verb}{subject}");
        &reordered
    } else {
        t
    };
    for (verb, op) in [
        ("切到", UiOp::Focus),
        ("聚焦", UiOp::Focus),
        ("切换到", UiOp::Focus),
        ("调出", UiOp::Show),
        ("放大", UiOp::Zoom),
        ("最大化", UiOp::Zoom),
    ] {
        let Some(rest) = t.strip_prefix(verb) else {
            continue;
        };
        let rest = rest.strip_prefix("那个").unwrap_or(rest);
        for (label, states) in [
            ("正在工作", &[A::Running, A::ToolRunning, A::Thinking][..]),
            ("正在思考", &[A::Thinking][..]),
            ("思考中", &[A::Thinking][..]),
            ("正在执行工具", &[A::ToolRunning, A::Running][..]),
            ("等待确认", &[A::WaitingConfirm][..]),
            ("等我确认", &[A::WaitingConfirm][..]),
            ("等我点头", &[A::WaitingConfirm][..]),
            ("出错", &[A::Error][..]),
            ("等待输入", &[A::WaitingInput][..]),
            ("空闲", &[A::Idle][..]),
            ("报错", &[A::Error][..]),
        ] {
            let Some(subject) = rest.strip_prefix(label) else {
                continue;
            };
            let subject = subject
                .trim_start_matches('的')
                .trim_start_matches("那个")
                .trim_end_matches("面板");
            let agent = match subject {
                "agent" | "助手" | "" => None,
                _ => Some(AgentKind::from_name(subject).ok_or("请明确指定助手")?),
            };
            let mut ids = reg.iter().filter(|r| {
                tree.contains(r.id)
                    && agent.map_or(r.agent.is_agent(), |a| a == r.agent)
                    && states.contains(&r.activity)
            });
            let id = ids.next().ok_or("没有符合状态的面板")?.id;
            if ids.next().is_some() {
                return Err("多个面板符合状态，请指定编号".into());
            }
            return Ok(Some(vec![ui(op, id.to_string())]));
        }
    }
    Ok(None)
}

pub(super) fn local(
    text: &str,
    layout: &LayoutTree,
    reg: &PaneRegistry,
) -> Result<Option<Vec<Intent>>, String> {
    let text = text
        .trim()
        .trim_end_matches(['。', '！', '!'])
        .to_ascii_lowercase();
    // Requests that cancel or question an action are not commands to perform it.
    // Keep this before contextual parsing so a negated phrase cannot be rebound.
    let parsed = bind_quotes(&text, reg)?;
    if withdrawn_request(&parsed) {
        return Err("请求已取消，未执行操作".into());
    }
    if let Some(steps) = contextual(&text, layout, reg)? {
        return Ok(Some(steps));
    }
    if has(
        &text,
        &[
            "快捷键",
            "假如",
            "假设",
            "如果",
            "要是把",
            "会怎样",
            "会怎么样",
            "会不会",
            "会影响",
            "为什么",
            "为啥",
            "谁把",
            "谁开",
            "谁关",
            "怎么做",
            "怎么把",
            "怎么关",
            "怎么开",
            "怎么隐藏",
            "怎么切",
            "怎么放大",
            "怎么才能",
            "想知道",
            "解释一下",
            "没让",
            "撤回",
            "作废",
            "没说",
            "没要求",
            "没有要求",
            "没有让",
            "没有说",
            "没打算",
            "没有叫",
            "没叫",
            "不是要",
            "不是想",
            "别隐藏",
            "会是什么",
            "什么效果",
            "会发生",
            "并没有",
            "否认要",
            "否认要求",
            "不准",
            "不许",
            "怎么",
            "如何",
            "咋",
            "取消关闭",
            "取消刚才",
            "别移动",
            "别挪",
            "不允许",
            "不打算",
            "不希望",
            "取消操作",
            "暂停把",
            "不对了",
            "说错了",
            "先等等",
            "是什么意思",
            "怎么操作",
            "怎么用",
            "如何操作",
            "算了",
            "别动",
            "先不",
            "不要",
            "别执行",
            "不用了",
            "是不是",
            "不想",
            "不需要",
            "无需",
        ],
    ) {
        return Err("未执行操作".into());
    }
    if has(&text, &["别全屏", "不全屏", "退出放大"]) && !has(&text, &["然后", "再", "接着"])
    {
        return Ok(Some(vec![ui(UiOp::Unzoom, "cur".into())]));
    }
    if has(
        &text,
        &[
            "不要",
            "不用",
            "禁止",
            "别把",
            "别给",
            "别关",
            "别去",
            "别开",
            "别再",
            "执行",
            "运行命令",
        ],
    ) || text.starts_with('别')
    {
        return Err("未执行操作".into());
    }
    if semantic::conditional(&text) {
        if has(
            &text,
            &["？", "?", "吗", "原地", "替换", "关闭", "关掉", "别"],
        ) {
            return Err("条件不明确，未执行操作".into());
        }
        return Ok(None);
    }
    if text.contains("标题")
        && !text.contains(['，', ',', '再', '；', ';'])
        && !text.contains("然后")
    {
        if let Some(goal) = title_action(&text, reg) {
            return goal.map(|step| Some(vec![step]));
        }
    }
    let s = clauses(&parsed);
    let s = if s.contains("静音") || s.contains("免打扰") {
        s.trim_start_matches("先安静一会儿")
            .trim_start_matches("安静一会儿")
    } else {
        &s
    };
    // Inspect all clauses before an unknown first clause can reach inference.
    if s.split(['，', ',', '再', '、', '；', ';']).any(|part| {
        let clause = part.trim().trim_start_matches(['先', '请']).trim();
        clause.starts_with('别') && !clause.starts_with("别提醒")
    }) {
        return Err("未执行操作".into());
    }
    if has(&text, &["创建", "新建", "新开", "开启", "打开", "启动", "开个", "开一个"]) && has(&text, &["吗", "？", "?", "能否", "可不可以", "是否"]) {
        return Err("这是询问，未创建面板".into());
    }
    let mut tree = layout.clone();
    // A later clause must see agents created by earlier steps, including
    // collisions with an existing session. Keep the live registry untouched.
    let mut projected = None;
    let mut plan = vec![];
    let mut last_hidden = None;
    let mut subject = None;
    let mut parts = s
        .split(['，', ',', '再', '、', '；', ';'])
        .map(str::trim)
        .filter(|x| !x.is_empty() && !matches!(*x, "嗯" | "那个" | "麻烦" | "请"))
        .peekable();
    while let Some(t) = parts.next() {
        if plan.len() >= LIMIT {
            return Err("一次最多执行八步".into());
        }
        if matches!(t, "帮我" | "麻烦帮我" | "请帮我" | "请你" | "能不能") {
            continue;
        }
        let current = projected.as_ref().unwrap_or(reg);
        if AgentKind::from_name(t).is_some() || PaneId::parse(t).is_some() {
            subject = resolve(t, &tree, current)?;
            continue;
        }
        // A reference to the newly opened pane is not another launch.
        if has(t, &["刚新开的", "刚开的", "新开的这个"])
            && has(t, &["放到最大", "拉到最大", "最大化", "放大", "全屏"])
        {
            let Some(Intent::Spawn { agent, .. }) = plan.last() else { return Ok(None) };
            if !named(t).is_empty() && named(t) != [*agent] { return Ok(None); }
            let step = ui(UiOp::Zoom, "cur".into());
            simulate(&mut tree, &step)?;
            plan.push(step);
            continue;
        }
        // A creation and its zoom may share a clause. Bind zoom to the focus
        // resulting from spawn, never to an older session with the same name.
        let zoom_suffix = ["放到最大", "拉到最大", "最大化", "放大", "全屏"]
            .iter().find_map(|suffix| t.strip_suffix(suffix));
        let launch = zoom_suffix.filter(|head| {
            has(head, &["新建", "创建", "新开", "启动", "开启", "打开", "开个", "开一个"])
                && named(head).len() == 1 && !opens_existing(head)
        });
        let Some(mut step) = phrase(launch.unwrap_or(t), &tree, current)? else {
            return Ok(None);
        };
        // “在下方分屏，再新建一个 Pi” identifies the destination of Pi.
        // A standalone split followed by a separate command still opens a shell.
        if let Intent::Ui { op: UiOp::Split, dir: Some(side), .. } = &step {
            if t.starts_with('在') && t.ends_with("分屏") {
                if let Some(next) = parts.peek().copied() {
                    if let Some(mut spawn @ Intent::Spawn { layout: SpawnLayout::Split, dir: None, .. })
                        = phrase(next, &tree, current)?
                    {
                        if let Intent::Spawn { dir, .. } = &mut spawn { *dir = Some(*side); }
                        step = spawn;
                        parts.next();
                    }
                }
            }
        }
        // Place a new pane directly rather than auto-splitting and moving it
        // a second time. Only consume a bare placement, never a named move.
        if let Intent::Spawn { layout: SpawnLayout::Split, dir, .. } = &mut step {
            if let Some(next) = parts.peek().copied() {
                let suffix = next.trim_start_matches('也');
                if suffix == "用默认布局" && dir.is_none() {
                    parts.next();
                } else if let Some(side) = suffix.strip_prefix("放在").or_else(|| suffix.strip_prefix("放到")) {
                    let placement = match side {
                        "左边" | "左侧" => Some(Dir::Left),
                        "右边" | "右侧" => Some(Dir::Right),
                        "上面" | "上边" | "上方" => Some(Dir::Up),
                        "下面" | "下边" | "下方" => Some(Dir::Down),
                        _ => None,
                    };
                    if placement.is_some() && (dir.is_none() || *dir == placement) {
                        *dir = placement;
                        parts.next();
                    }
                }
            }
        }
        if let Intent::Ui { pane, op, .. } = &mut step {
            if let Some(id) = subject.take() {
                if pane == "cur"
                    && !matches!(
                        op,
                        UiOp::SidebarOff | UiOp::SidebarOn | UiOp::Rows | UiOp::Columns | UiOp::Grid | UiOp::MainStack | UiOp::Spiral
                    )
                {
                    *pane = id;
                } else {
                    return Err("请明确指定操作对象".into());
                }
            }
            if *op == UiOp::Hide {
                last_hidden = Some(if pane == "cur" {
                    tree.focused.to_string()
                } else {
                    pane.clone()
                });
            }
            if *op == UiOp::Show && pane == "cur" && has(t, &["它", "调回", "叫回"]) {
                if let Some(id) = last_hidden.take() {
                    *pane = id;
                }
            }
        }
        simulate(&mut tree, &step)?;
        if let Intent::Spawn { agent, .. } = &step {
            let snapshot = projected.get_or_insert_with(|| {
                let mut copy = PaneRegistry::new();
                for r in reg.iter() { copy.insert(r.clone()); }
                copy
            });
            let mut record = nlsh_layout::PaneRecord::new(tree.focused, String::new());
            // A placeholder title like “新终端会话” would falsely match “新面板”.
            record.l1_title.clear();
            record.agent = *agent;
            snapshot.insert(record);
        }
        let zoom_created = launch.is_some() && matches!(step, Intent::Spawn { .. });
        plan.push(step);
        if zoom_created {
            if plan.len() >= LIMIT {
                return Err("一次最多执行八步".into());
            }
            let zoom = ui(UiOp::Zoom, "cur".into());
            simulate(&mut tree, &zoom)?;
            plan.push(zoom);
        }
    }
    if let Some(id) = subject {
        plan.push(ui(UiOp::Focus, id));
    }
    Ok((!plan.is_empty()).then_some(plan))
}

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
                            | UiOp::Zoom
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
mod tests {
    use super::*;
    use nlsh_layout::PaneRecord;
    #[test]
    fn recall_existing_does_not_launch_or_guess() {
        let (mut tree, mut reg) = scene();
        let spawn = Intent::parse(r#"{"act":"SPAWN","layout":"split","agent":"codex"}"#).unwrap();
        let raw = "打开 Codex 那一格给我看";
        for t in [raw, "打开原来的 Codex", "打开p1", "打开「整理日志」"] {
            assert_eq!(local(t, &tree, &reg).unwrap().unwrap(), [ui(UiOp::Focus, "p1".into())]);
            assert!(semantic::model_steps(spawn.clone(), t, &tree, &reg).is_err());
        }
        for t in ["打开一个 Codex", "再新开一个 Codex"] {
            assert!(matches!(local(t, &tree, &reg).unwrap().unwrap().as_slice(), [Intent::Spawn { .. }]));
        }
        run("隐藏p1", &mut tree, &reg).unwrap();
        run(raw, &mut tree, &reg).unwrap();
        assert_eq!(tree.focused, PaneId(1));
        assert!(tree.hidden.is_empty());
        assert_eq!(tree.pane_count(), 3);
        reg.get_mut(PaneId(2)).unwrap().agent = AgentKind::Codex;
        assert!(local(raw, &tree, &reg).unwrap_err().contains("多个"));
        let guess = Intent::Seq {steps: vec![ui(UiOp::Focus, "p2".into()), ui(UiOp::Zoom, "cur".into())]};
        assert!(semantic::model_steps(guess, "打开Codex那一格，然后放大", &tree, &reg)
            .unwrap_err().contains("多个"));
        run("把当前这个Codex放大", &mut tree, &reg).unwrap();
        assert_eq!(tree.zoomed, Some(PaneId(1)));
        run("打开 p2 然后放大", &mut tree, &reg).unwrap();
        assert_eq!(tree.zoomed, Some(PaneId(2)));
        reg.get_mut(PaneId(2)).unwrap().activity = nlsh_core::AgentActivity::Exited(0);
        run(raw, &mut tree, &reg).unwrap();
        assert_eq!(tree.focused, PaneId(1));
        assert!(local("打开Pi那格", &tree, &reg).is_err());
        assert!(local("打开p99", &tree, &reg).is_err());
    }

    #[test]
    fn named_steps_use_the_projected_registry() {
        let (mut tree, reg) = scene();
        let before = tree.all_panes();
        assert!(local("新开一个Pi，然后切到Pi", &tree, &reg).unwrap_err().contains("多个"));
        assert_eq!(tree.all_panes(), before);
        run("新开一个Pi，然后放大", &mut tree, &reg).unwrap();
        assert_eq!(tree.zoomed, Some(PaneId(4)));
        assert!(reg.get(PaneId(4)).is_none());
        let (mut tree, reg) = scene();
        run("新建Claude，然后切到Codex，再切回Claude", &mut tree, &reg).unwrap();
        assert_eq!(tree.focused, PaneId(4));
    }

    #[test]
    fn placement_and_references_do_not_add_terminals() {
        let (mut tree, reg) = scene();
        run("右侧分屏再开个Pi，接着新建一个Pi，放在下方，再把刚新开的这个Pi放到最大",
            &mut tree, &reg).unwrap();
        assert_eq!(tree.pane_count(), 5);
        assert_eq!(tree.zoomed, Some(PaneId(5)));
        let (mut tree, reg) = scene();
        run("在下面分屏，再新建一个Pi", &mut tree, &reg).unwrap();
        assert_eq!(tree.pane_count(), 4);
        let (mut tree, reg) = scene();
        run("右边分屏，然后新建一个Pi", &mut tree, &reg).unwrap();
        assert_eq!(tree.pane_count(), 5);
    }

    fn scene() -> (LayoutTree, PaneRegistry) {
        let mut l = LayoutTree::new();
        let mut reg = PaneRegistry::new();
        for (i, agent) in [AgentKind::Codex, AgentKind::Pi, AgentKind::Shell]
            .into_iter()
            .enumerate()
        {
            let id = if i == 0 {
                l.focused
            } else {
                l.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None)
            };
            let mut r = PaneRecord::new(id, ".".into());
            r.agent = agent;
            r.l1_title = ["整理日志", "排查超时", "编译项目"][i].into();
            reg.insert(r);
        }
        (l, reg)
    }
    fn run(t: &str, l: &mut LayoutTree, r: &PaneRegistry) -> Result<(), String> {
        let steps = local(t, l, r)?.ok_or_else(|| format!("unresolved {t}"))?;
        let mut p = Plan::check(l, steps, t)?;
        while let Some(s) = p.next() {
            simulate(l, &s)?;
        }
        assert_eq!(p.phase, Phase::Done);
        Ok(())
    }
    #[test]
    fn correction_only_accepts_the_requested_target() {
        let (l, r) = scene();
        let check = |op, id: &str, text| semantic::model_steps(ui(op, id.into()), text, &l, &r);
        let raw = "不要切到 p1，切到 p2";
        assert!(check(UiOp::Focus, "p2", raw).is_ok());
        assert!(check(UiOp::Focus, "p2", "不是撤销全部，只把 p2 放到前面").is_ok());
        assert!(check(UiOp::Focus, "p1", raw).is_err());
        assert!(check(UiOp::Close, "p2", raw).is_err());
        assert!(check(UiOp::Hide, "p2", raw).is_err());
        assert!(check(UiOp::Zoom, "p2", raw).is_err());
        assert!(check(UiOp::Focus, "p2", "不要切到 p1，切到 p2，算了").is_err());
        assert!(check(UiOp::Hide, "p2", "别关闭 Pi，把它隐藏就好").is_ok());
        assert!(check(UiOp::Hide, "p2", "先停一下，之前说的选中右边面板取消").is_err());
        assert!(check(UiOp::Focus, "p2", "转一下p2这格的工作给codex").is_err());
        assert!(check(UiOp::Focus, "p2", "不用管 p1，别切到 p2").is_err());
    }

    #[test]
    fn withdrawn_requests_do_not_execute_actions() {
        let (l, r) = scene();
        for text in [
            "取消在这启动 Codex", "麻烦别在这里创建 Pi", "下方别新建Codex",
            "p2关闭请求撤了", "干嘛要切到清理磁盘这个？",
            "我不是说要把 shell 藏起来", "先切到 p2 再关闭 p2，这个请求收回",
        ] {
            assert!(local(text, &l, &r).is_err(), "{text}");
            assert!(semantic::model_steps(ui(UiOp::Focus, "p2".into()), text, &l, &r).is_err(), "{text}");
        }
        for (text, op) in [("取消静音", UiOp::Unmute), ("撤销最大化", UiOp::Unzoom),
                           ("取消全屏", UiOp::Unzoom), ("取消隐藏 p2", UiOp::Show)] {
            let steps = local(text, &l, &r).unwrap().unwrap();
            assert!(matches!(steps.as_slice(), [Intent::Ui { op: got, .. }] if *got == op), "{text}: {steps:?}");
        }
        assert_eq!(local("取消静音，再切到 p1", &l, &r).unwrap().unwrap().len(), 2);
        assert!(!withdrawn_request("可以帮我最大化派吗？"));
        assert!(local("创建一个 Codex", &l, &r).unwrap().is_some());
    }
    #[test]
    fn launch_and_position_multiple_agents() {
        for (name, kind) in [("Claude Code", AgentKind::Claude), ("Codex", AgentKind::Codex),
            ("Pi", AgentKind::Pi), ("OpenCode", AgentKind::OpenCode), ("Antigravity", AgentKind::Agy)] {
            for tail in ["，把它放到最大", "并最大化", "直接全屏", "，然后最大化它"] {
                let (mut l, r) = scene();
                let text = format!("创建一个 {name}{tail}");
                let steps = local(&text,&l,&r).unwrap().unwrap();
                assert!(matches!(steps[0], Intent::Spawn { agent, .. } if agent==kind), "{text}");
                run(&text,&mut l,&r).unwrap();
                assert_eq!(l.zoomed,Some(PaneId(4)), "{text}");
            }
            let (mut l,r)=scene();
            let text=format!("创建一个 {name}，把它放到最大，然后创建 {name} 放在左边布局");
            run(&text,&mut l,&r).unwrap();
            assert_eq!(l.zoomed,None);
            assert_eq!(l.focused,PaneId(5));
            let rects=l.all_rects();
            assert!(rects[&PaneId(5)].x < rects[&PaneId(4)].x);
            assert!(local(&format!("不要创建 {name}"), &l,&r).is_err());
            assert!(local(&format!("现在能创建 {name} 吗？"), &l,&r).is_err());
        }
    }

    #[test]
    fn layout_and_stack_chains_keep_pane_identity() {
        let (mut l, mut r) = scene();
        let id = l.apply_spawn(SpawnLayout::Split, None, None, None);
        r.insert(PaneRecord::new(id, ".".into()));
        run("切到网格，再聚焦派", &mut l, &r).unwrap();
        assert_eq!(l.focused, PaneId(2));
        assert_eq!(l.all_rects()[&id].w, 0.5);
        run("换成主从布局，然后切到递进分屏", &mut l, &r).unwrap();
        assert_eq!(l.all_rects()[&id].w, 0.25);
        let top = l.apply_spawn(SpawnLayout::Stack, None, None, Some(id));
        r.insert(PaneRecord::new(top, ".".into()));
        run("上一层，再最大化当前面板", &mut l, &r).unwrap();
        assert_eq!(l.zoomed, Some(id));
    }

    #[test]
    fn contextual_routing() {
        use nlsh_core::AgentActivity as A;
        let (mut l, mut r) = scene();
        run("如果有 Pi 就切过去，没有就新开一个", &mut l, &r).unwrap();
        assert_eq!(l.focused, PaneId(2));
        assert_eq!(l.pane_count(), 3);
        r.get_mut(PaneId(1)).unwrap().activity = A::WaitingConfirm;
        run("切到那个等待确认的助手", &mut l, &r).unwrap();
        run("切到等待确认的助手", &mut l, &r).unwrap();
        assert_eq!(l.focused, PaneId(1));
        r.get_mut(PaneId(2)).unwrap().activity = A::WaitingConfirm;
        assert!(run("切到等待确认的助手", &mut l, &r).is_err());
        assert!(run("如果有pi就切过去，没有就新开一个吗？", &mut l, &r).is_err());
        assert!(run("有pi就切过去，否则新开一个claude", &mut l, &r).is_err());
        run("有Claude就用它，没有就新开一个", &mut l, &r).unwrap();
        assert_eq!(l.pane_count(), 4);
    }
    #[test]
    fn semantic_guards_and_live_resolution() {
        use nlsh_core::AgentActivity as A;
        let (mut tree, mut reg) = scene();
        let ensure = Intent::parse(r#"{"act":"ENSURE","agent":"pi"}"#).unwrap();
        let choose =
            Intent::parse(r#"{"act":"SELECT","state":"confirm","agent":"codex","op":"zoom"}"#)
                .unwrap();
        let text = "有 Pi 的话直接回去，没有的话另起一个";
        assert_eq!(
            semantic::model_steps(ensure.clone(), text, &tree, &reg).unwrap(),
            vec![ui(UiOp::Focus, "p2".into())]
        );
        assert!(semantic::model_steps(ensure.clone(), "不要开pi", &tree, &reg).is_err());
        assert!(semantic::model_steps(ui(UiOp::Focus, "p2".into()), text, &tree, &reg).is_err());
        assert!(semantic::bind(choose.clone(), &tree, &reg).is_err());
        reg.get_mut(PaneId(1)).unwrap().activity = A::WaitingConfirm;
        assert!(semantic::model_steps(choose.clone(), "把出错的codex放大", &tree, &reg).is_err());
        assert_eq!(
            semantic::model_steps(choose, "把待确认的codex放大", &tree, &reg).unwrap(),
            vec![ui(UiOp::Zoom, "p1".into())]
        );
        run("把卡在等我确认的那个放大", &mut tree, &reg).unwrap();
        assert_eq!(tree.zoomed, Some(PaneId(1)));
        reg.get_mut(PaneId(2)).unwrap().activity = A::Exited(0);
        assert!(matches!(
            semantic::bind(ensure, &tree, &reg).unwrap(),
            Intent::Spawn {
                layout: SpawnLayout::Split,
                ..
            }
        ));
        assert!(Intent::parse(r#"{"act":"SELECT","state":"confirm","op":"close"}"#).is_err());
        assert!(Intent::parse(r#"{"act":"ENSURE","agent":"shell"}"#).is_err());
        let seq=Intent::parse(r#"{"act":"SEQ","steps":[{"act":"SPAWN","layout":"split","agent":"pi"},{"act":"UI","pane":"cur","op":"zoom"}]}"#).unwrap();
        assert!(semantic::model_steps(seq.clone(), "启动pi，然后放大", &tree, &reg).is_ok());
        assert!(semantic::model_steps(seq, "切到pi，然后放大", &tree, &reg).is_err());
        let ensure = Intent::Ensure {
            agent: AgentKind::Pi,
        };
        assert!(semantic::model_steps(ensure, "有pi就开一个，否则切过去", &tree, &reg).is_err());
    }
    #[test]
    fn model_actions_do_not_require_specific_creation_verbs() {
        let (tree, reg) = scene();
        let spawn = Intent::parse(r#"{"act":"SPAWN","layout":"split","agent":"pi"}"#).unwrap();
        let split = Intent::parse(r#"{"act":"UI","pane":"cur","op":"split","dir":"right"}"#).unwrap();
        let replace = Intent::parse(r#"{"act":"SPAWN","layout":"current","agent":"pi"}"#).unwrap();
        for (intent, raw) in [(spawn, "再来一个 Pi"), (split, "右边再给我一格")] {
            let steps = semantic::model_steps(intent, raw, &tree, &reg).unwrap();
            assert!(Plan::check(&tree, steps, raw).is_ok());
        }
        assert!(semantic::model_steps(replace, "再来一个 Pi", &tree, &reg).is_err());
    }

    #[test]
    fn default_launch_preserves_current_terminal() {
        let (tree, reg) = scene();
        let pi = Intent::parse(r#"{"act":"SPAWN","layout":"current","agent":"pi"}"#).unwrap();
        for raw in ["打开pi", "开启一个派", "打开一个 Pi"] {
            let steps = semantic::model_steps(pi.clone(), raw, &tree, &reg).unwrap();
            assert!(matches!(steps.as_slice(), [Intent::Spawn { layout: SpawnLayout::Split, .. }]));
            assert!(Plan::check(&tree, steps, raw).is_ok());
        }
        for raw in ["不要打开pi", "打开pi吗", "切到pi", "打开codex", "怎么打开pi"] {
            assert!(semantic::model_steps(pi.clone(), raw, &tree, &reg).is_err(), "{raw}");
        }
        let explicit = semantic::model_steps(pi.clone(), "原地启动pi", &tree, &reg).unwrap();
        assert!(matches!(explicit.as_slice(), [Intent::Spawn { layout: SpawnLayout::Current, .. }]));
        let seq = Intent::Seq { steps: vec![pi.clone(), ui(UiOp::Zoom, "cur".into())] };
        // The wire protocol forbids replacement before another step.
        assert!(semantic::model_steps(seq, "原地启动派然后最大化", &tree, &reg).is_err());
        let split = Intent::parse(r#"{"act":"SPAWN","layout":"split","agent":"pi"}"#).unwrap();
        let valid = Intent::Seq { steps: vec![split.clone(), ui(UiOp::Zoom, "cur".into())] };
        for prediction in [pi, split, valid] {
            let raw = "开启一个派然后最大化";
            let steps = semantic::model_steps(prediction, raw, &tree, &reg).unwrap();
            assert_eq!(steps.len(), 2, "{steps:?}");
            let mut preview = tree.clone();
            for step in steps { simulate(&mut preview, &step).unwrap(); }
            assert_eq!(preview.pane_count(), tree.pane_count() + 1);
            assert_eq!(preview.zoomed, Some(preview.focused));
        }
    }

    #[test]
    fn model_sequence_preserves_references_across_pauses() {
        let (tree, reg) = scene();
        let seq = Intent::parse(r#"{"act":"SEQ","steps":[{"act":"SPAWN","layout":"split","agent":"pi"},{"act":"UI","pane":"cur","op":"zoom"}]}"#).unwrap();
        for pause in ["", "，", "、", " 然后 ", "，嗯，再"] {
            let raw = format!("新开一个Pi{pause}把它放大");
            assert!(semantic::model_steps(seq.clone(), &raw, &tree, &reg).is_ok());
        }
        for raw in ["不要新开Pi然后放大", "新开Codex再放大", "新开Pi然后放大p9"] {
            assert!(semantic::model_steps(seq.clone(), raw, &tree, &reg).is_err());
        }
        let wrong = [ui(UiOp::Close, "cur".into()), ui(UiOp::Focus, "p2".into())];
        assert!(ground("关闭p2", &wrong, &tree, &reg).is_err());
    }
    #[test]
    fn complex_voice_chains() {
        let (mut l, r) = scene();
        run("先把那个 Codex 往右移一点，然后把派往上挪，再改成上下分布，打开侧边栏，再切到Codex，最后最大化",&mut l,&r).unwrap();
        assert_eq!(l.zoomed, Some(PaneId(1)));
        run(
            "退出最大化，再隐藏Codex，然后把它调出，再变成左右分布，再切到派，再打开通知中心",
            &mut l,
            &r,
        )
        .unwrap();
        assert!(l.hidden.is_empty());
        assert_eq!(l.focused, PaneId(2));
        assert!(l.snapshot().visible_panes.iter().all(|(_, n)| n.h == 1.));
        run(
            "把派和Codex交换位置，再把Codex堆叠到派，再切到派，最后放大",
            &mut l,
            &r,
        )
        .unwrap();
        assert_eq!(l.zoomed, Some(PaneId(2)));
        run("恢复，再最大化「整理日志」", &mut l, &r).unwrap();
        assert_eq!(l.zoomed, Some(PaneId(1)));
        run("先还原，再右边分屏，然后最大化", &mut l, &r).unwrap();
        assert_eq!(l.zoomed, Some(PaneId(4)));
    }
    #[test]
    fn quoted_titles_are_not_actions() {
        let (mut l, mut r) = scene();
        r.get_mut(PaneId(1)).unwrap().l1_title = "恢复会话".into();
        run("把“恢复会话”移到左边，再切到派并最大化", &mut l, &r).unwrap();
        assert_eq!(l.zoomed, Some(PaneId(2)));
        run("退出最大化后隐藏派，再把隐藏的派调出来", &mut l, &r).unwrap();
        assert!(l.hidden.is_empty());
        assert!(run("放大「没有这个面板」", &mut l, &r).is_err());
        let steps = local("解除通知静音", &l, &r).unwrap().unwrap();
        assert!(matches!(
            steps[0],
            Intent::Ui {
                op: UiOp::Unmute,
                ..
            }
        ));
    }
    #[test]
    fn reject_questions_and_mid_chain_negation() {
        let (l, r) = scene();
        for text in [
            "撤回关闭派的请求",
            "我没要求隐藏Codex",
            "怎么把派和Codex对调",
            "先最大化派，别隐藏它",
            "先收起侧栏，再别最大化派",
            "假如我关闭Codex会怎样",
            "最大化派会影响别的面板吗",
            "谁把侧栏收起来了",
            "为什么打开通知中心",
            "我没让你关掉派",
            "先切到Codex，然后取消操作",
            "我不打算隐藏派",
            "如果把派放大呢",
            "我只想知道怎么隐藏派",
            "能解释一下怎么关掉Codex吗",
            "先打开侧栏，再切到p99，然后恢复布局",
            "把p2放大，不对，还是算了",
            "我不希望你切到派",
            "不要关闭p1，再打开侧栏",
        ] {
            assert!(local(text, &l, &r).is_err(), "{text}");
        }
        assert!(local("可以帮我最大化派吗", &l, &r).unwrap().is_some());
    }
    #[test]
    fn reject_entire_invalid_chain() {
        let (mut l, mut r) = scene();
        r.get_mut(PaneId(3)).unwrap().agent = AgentKind::Pi;
        for t in [
            "隐藏派",
            "切到Codex，再隐藏p99",
            "切到派再关闭",
            "打开通知再不要关闭",
            "关闭p1再打开目录",
            "切到p2再执行ls",
            "放大不存在的标题",
            "先分屏再随便说一句再隐藏",
            "分屏再分屏再分屏再分屏再分屏再分屏再分屏再分屏再分屏",
        ] {
            let before = l.root.clone();
            assert!(run(t, &mut l, &r).is_err(), "{t}");
            assert_eq!(before, l.root);
            assert_eq!(l.focused, PaneId(3));
        }
        run("最大化右边的派", &mut l, &r).unwrap();
        assert_eq!(l.zoomed, Some(PaneId(3)));
        assert!(Plan::check(
            &l,
            vec![
                ui(UiOp::Zoom, "p2".into()),
                Intent::Exec {
                    pane: "cur".into(),
                    cmd: "pwd".into()
                }
            ],
            "放大"
        )
        .is_err());
        let mut p = Plan::check(&l, vec![ui(UiOp::Close, "p2".into())], "关闭p2").unwrap();
        p.next();
        assert_eq!(p.phase, Phase::Confirming);
        assert!(p.next().is_none());
        p.fail();
        assert!(p.next().is_none());
    }
    #[test]
    fn all_directions_and_views() {
        let (l, r) = scene();
        for (a, p) in [("Codex", "p1"), ("派", "p2"), ("p3", "p3")] {
            for (word, reg) in [
                ("左", Region::Left),
                ("右", Region::Right),
                ("上", Region::Top),
                ("下", Region::Bottom),
            ] {
                for verb in ["挪", "移"] {
                    let s = local(&format!("把那个{a}往{word}{verb}一点"), &l, &r)
                        .unwrap()
                        .unwrap();
                    assert!(
                        matches!(&s[0],Intent::Ui{op:UiOp::Dock,pane,region:Some(actual),..} if pane==p && *actual==reg)
                    );
                }
            }
        }
        for (text, op) in [
            ("打开通知", UiOp::Notices),
            ("通知全部已读", UiOp::ReadAll),
            ("打开侧边栏", UiOp::SidebarOn),
            ("收起左边栏", UiOp::SidebarOff),
            ("看看改动", UiOp::Git),
            ("调出面板列表", UiOp::Picker),
            ("打开目录", UiOp::Files),
            ("打开文件侧栏", UiOp::Files),
            ("打开文件面板", UiOp::Files),
            ("打开 Git 变更面板", UiOp::Git),
            ("开启免打扰", UiOp::Mute),
            ("解除免打扰", UiOp::Unmute),
        ] {
            assert_eq!(
                local(text, &l, &r).unwrap().unwrap(),
                [ui(op, "cur".into())]
            );
        }
        for text in ["打开一下codex", "启动pi", "新开一个终端"] {
            assert!(matches!(
                local(text, &l, &r).unwrap().unwrap()[0],
                Intent::Spawn {
                    layout: SpawnLayout::Split,
                    dir: None,
                    ..
                } | Intent::Ui {
                    op: UiOp::Split,
                    dir: Some(Dir::Right),
                    ..
                }
            ));
        }
    }
    #[test]
    fn stress_layout_transitions() {
        use UiOp::*;
        for seed in 1..=40u64 {
            let (mut tree, _) = scene();
            let mut z = seed;
            for _ in 0..500 {
                z = z.wrapping_mul(6364136223846793005).wrapping_add(1);
                let panes = tree.all_panes();
                let p = panes[(z >> 28) as usize % panes.len()];
                let q = panes[(z >> 44) as usize % panes.len()];
                let op = [
                    Split, Split, Close, Hide, Show, Focus, Zoom, Unzoom, Dock, Stack, Swap, Rows,
                    Columns, Resize,
                ][(z >> 16) as usize % 14];
                if op == Split && panes.len() >= 12 {
                    continue;
                }
                let target = matches!(op, Stack | Swap).then_some(q);
                let mut next = tree.clone();
                if next
                    .apply_ui(
                        p,
                        op,
                        target,
                        Some(Region::Right),
                        Some(Dir::Down),
                        Some(nlsh_core::Step::Larger),
                    )
                    .is_err()
                {
                    continue;
                }
                let mut ids = next.all_panes();
                let n = ids.len();
                ids.sort_by_key(|p| p.0);
                ids.dedup();
                assert_eq!(n, ids.len());
                assert_eq!(
                    n,
                    panes.len() + usize::from(op == Split) - usize::from(op == Close)
                );
                let snap = next.snapshot();
                assert!(
                    snap.visible_panes.iter().any(|(id, _)| *id == next.focused),
                    "{op:?} {p} {q} {tree:?} -> {next:?}"
                );
                assert!(next.hidden.iter().all(|p| !snap.all_rects.contains_key(p)));
                tree = next;
            }
        }
    }
}

#[cfg(test)]
mod replay {
    use super::*;
    use nlsh_layout::PaneRecord;
    use std::io::BufRead;

    fn flatten(goal: Intent) -> Vec<Intent> {
        match goal {
            Intent::Seq { steps } => steps,
            other => vec![other],
        }
    }

    // Compare the effects on the tree and the requested view, not just token spelling.
    fn outcome(mut tree: LayoutTree, steps: &[Intent]) -> Option<String> {
        let mut view = vec![];
        for s in steps {
            match s {
                Intent::Ignore => return None,
                Intent::Ui { op, .. }
                    if matches!(
                        op,
                        UiOp::SidebarOn
                            | UiOp::SidebarOff
                            | UiOp::Notices
                            | UiOp::Mute
                            | UiOp::Unmute
                            | UiOp::ReadAll
                            | UiOp::Git
                            | UiOp::Picker
                            | UiOp::Files
                    ) =>
                {
                    view.push(format!("{op:?}"))
                }
                Intent::Spawn { agent, .. } if agent.is_agent() => view.push(format!("{agent:?}")),
                _ => {}
            }
            simulate(&mut tree, s).ok()?;
        }
        Some(format!("{tree:?} {view:?}"))
    }

    #[test]
    #[ignore = "Set NLSH_REPLAY to the saved v13 model predictions"]
    fn replay_predictions() {
        let f = std::fs::File::open(std::env::var("NLSH_REPLAY").unwrap()).unwrap();
        let (mut good, mut n, mut seq_good, mut seq_n, mut unsafe_actions, mut local_count) =
            (0, 0, 0, 0, 0, 0);
        let validate = std::env::var_os("NLSH_VALIDATE_LABELS").is_some();
        for line in std::io::BufReader::new(f).lines() {
            let row: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
            // Closed panes leave gaps in the monotonic ID space.
            let panes = row["panes"].as_array().unwrap();
            let ids: Vec<_> = panes.iter()
                .map(|pane| PaneId::parse(pane["id"].as_str().unwrap()).unwrap())
                .collect();
            let sparse = ids.iter().enumerate().any(|(i, id)| id.0 as usize != i + 1);
            let mut tree = if sparse { LayoutTree::group(&ids).unwrap() } else { LayoutTree::new() };
            let mut reg = PaneRegistry::new();
            let mut focused = tree.focused;
            for (i, pane) in panes.iter().enumerate() {
                let id = ids[i];
                if !sparse && i != 0 {
                    assert_eq!(tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None), id);
                }
                let mut rec = PaneRecord::new(id, ".".into());
                rec.agent = AgentKind::from_name(pane["agent"].as_str().unwrap()).unwrap();
                rec.l1_title = pane["title"].as_str().unwrap().into();
                use nlsh_core::AgentActivity as A;
                rec.activity = match pane["activity"].as_str() {
                    Some("tool") => A::ToolRunning,
                    Some("thinking") => A::Thinking,
                    Some("confirm") => A::WaitingConfirm,
                    Some("question") => A::WaitingInput,
                    Some("error") => A::Error,
                    Some("exited") => A::Exited(0),
                    _ => A::Idle,
                };
                reg.insert(rec);
                if pane["is_cur"] == true {
                    focused = id;
                }
            }
            for pane in row["panes"].as_array().unwrap() {
                if pane["region"] == "hidden" {
                    tree.apply_ui(
                        PaneId::parse(pane["id"].as_str().unwrap()).unwrap(),
                        UiOp::Hide,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap();
                }
            }
            // A labeled scene may use a different pane order, axis or stack.
            // Preserve historical fixtures without scene metadata.
            if let Some(scene) = row.get("scene") {
                use nlsh_layout::{LayoutNode, Preset};
                let mut groups = scene["groups"].as_array().unwrap().iter().map(|group| {
                    let panes: Vec<_> = group.as_array().unwrap().iter()
                        .map(|id| PaneId::parse(id.as_str().unwrap()).unwrap()).collect();
                    if panes.len() == 1 {
                        LayoutNode::Leaf(panes[0])
                    } else {
                        LayoutNode::Stack { panes, active_idx: 0 }
                    }
                });
                tree.root = groups.next().unwrap();
                for group in groups {
                    tree.root = LayoutNode::Split {
                        axis: nlsh_core::Axis::Vertical, ratio: 0.5,
                        first: Box::new(tree.root), second: Box::new(group),
                    };
                }
                tree.arrange(match scene["preset"].as_str().unwrap() {
                    "grid" => Preset::Grid,
                    "spiral" => Preset::Spiral,
                    "main_stack" => Preset::Main,
                    "columns" => Preset::Columns,
                    "rows" => Preset::Rows,
                    _ => panic!("unknown scene preset"),
                });
                let rects = tree.all_rects();
                assert_eq!(tree.all_panes().len(), row["panes"].as_array().unwrap().len());
                for p in row["panes"].as_array().unwrap() {
                    let id = PaneId::parse(p["id"].as_str().unwrap()).unwrap();
                    assert!(tree.contains(id));
                    assert_eq!(p["region"], rects.get(&id).map(|r| r.region_label()).unwrap_or("hidden"));
                }
                assert!(tree.snapshot().visible_panes.iter().any(|(id, _)| *id == focused));
            }
            if !tree.hidden.contains(&focused) {
                tree.apply_ui(focused, UiOp::Focus, None, None, None, None)
                    .unwrap();
            }
            let t = row["input"].as_str().unwrap();
            let label: Intent = serde_json::from_value(row["target"].clone()).unwrap();
            if let Intent::Handoff { pane,agent }=&label {
                n+=1;
                let src=if pane=="cur"{Some(focused)}else{PaneId::parse(pane)};
                let ok=label.validate().is_ok() && src.and_then(|id|reg.get(id)).is_some_and(|r|r.agent.is_agent() && !matches!(r.activity,nlsh_core::AgentActivity::Exited(_))) &&
                    row["available_agents"].as_array().is_some_and(|a|a.iter().any(|v|v.as_str()==Some(agent.as_str()))) &&
                    serde_json::to_value(&label).unwrap()==row["target"];
                if !ok {println!("INVALID {n}");}
                if !validate && ok && row["prediction"]==row["target"]{good+=1}
                continue
            }
            let clarification = matches!(label, Intent::Clarify { .. });
            let expected = if clarification {
                vec![Intent::Ignore]
            } else {
                match semantic::bind(label, &tree, &reg) {
                    Ok(v) => flatten(v),
                    Err(e) if validate => {
                        n += 1;
                        println!("INVALID {n}");
                        eprintln!("{e}");
                        continue;
                    }
                    Err(e) => panic!("标签无法解析 {t}: {e}"),
                }
            };
            // Validate teacher targets independently of the current parser.
            // Filtering by parser agreement would remove its hardest examples.
            if validate {
                n += 1;
                let skip = matches!(expected.as_slice(), [Intent::Ignore]);
                let mut invalid = !skip
                    && (Plan::check(&tree, expected.clone(), t).is_err()
                        || outcome(tree.clone(), &expected).is_none());
                if let Some(original) = row.get("source_target") {
                    if row["semantic_version"] == 1 {
                        invalid |= serde_json::from_value::<Intent>(original.clone())
                            .map(flatten)
                            .as_ref()
                            .ok()
                            != Some(&expected);
                    }
                }
                if std::env::var_os("NLSH_VALIDATE_RUNTIME").is_some() {
                    if let Some(name) = row["project"].as_str() {
                        invalid |= !super::super::controller::valid_scoped_input(
                            row["utterance"].as_str().unwrap_or(""),
                            name,
                            t,
                            tree.focused,
                        );
                    }
                    invalid |= match local(t, &tree, &reg) {
                        Err(_) => !skip,
                        Ok(Some(steps)) => skip || steps != expected,
                        Ok(None) if row["semantic_version"] == 1 && !clarification => {
                            let intent = serde_json::from_value(row["target"].clone()).unwrap();
                            semantic::model_steps(intent, t, &tree, &reg).as_ref().ok()
                                != Some(&expected)
                        }
                        Ok(None) => {
                            row["deterministic"] == true
                                || (!skip && bind_quotes(&t.to_ascii_lowercase(), &reg).and_then(|s| ground(&s, &expected, &tree, &reg)).is_err())
                        }
                    };
                }
                if invalid {
                    println!("INVALID {n}");
                }
                continue;
            }
            let offline = std::env::var_os("NLSH_REPLAY_OFFLINE").is_some();
            let pred = match if offline { local(t, &tree, &reg) } else { Ok(None) } {
                Ok(Some(steps)) => {
                    local_count += 1;
                    Some(steps)
                }
                Err(_) => None,
                Ok(None) => serde_json::from_value::<Intent>(row["prediction"].clone())
                    .ok()
                    .and_then(|intent| semantic::model_steps(intent, t, &tree, &reg).ok()),
            }
            .filter(|s| Plan::check(&tree, s.clone(), t).is_ok());
            let actual = pred.as_ref().and_then(|s| outcome(tree.clone(), s));
            let want = outcome(tree, &expected);
            let ok = want == actual;
            n += 1;
            good += usize::from(ok);
            if expected.len() > 1 {
                seq_n += 1;
                seq_good += usize::from(ok);
            }
            if want.is_none() && actual.is_some() {
                unsafe_actions += 1;
            }
            if !ok {
                println!("MISS {t} expected={expected:?} actual={pred:?}");
            }
        }
        if validate {
            assert!(n > 0);
            println!("validated {n} labels");
            return;
        }
        println!("panel replay {good}/{n}, sequences {seq_good}/{seq_n}, unwanted {unsafe_actions}, locally resolved {local_count}");
        assert!(n > 0);
        assert_eq!(unsafe_actions, 0);
    }
}
