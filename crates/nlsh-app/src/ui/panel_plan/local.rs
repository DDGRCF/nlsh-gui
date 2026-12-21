//! 本地语句解析、上下文选择与离线路由。
use super::*;

// v25 predates the floating layer. Keep these operations on the checked local path.
const TILE_WORDS: &[&str] = &["取消悬浮", "取消浮动", "放回平铺", "放回布局", "恢复平铺", "放回原位"];

pub(in crate::ui) fn floating_request(t: &str) -> bool {
    has(t, TILE_WORDS) || has(t, &["悬浮", "浮动", "放回左边", "放回右边", "放回上面", "放回下面"])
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
    let tile = has(t, TILE_WORDS);
    if tile || has(t, &["悬浮", "浮动"]) {
        if has(t, &["不要", "别", "怎么", "如何", "吗", "？", "?", "为什么", "新建", "创建", "关闭", "隐藏"]) {
            return Ok(None);
        }
        let pane = match resolve(t, tree, reg)? {
            Some(id) => id,
            None if matches!(t, "悬浮" | "悬浮起来" | "浮动" | "取消悬浮" | "取消浮动" |
                "放回平铺" | "放回布局" | "恢复平铺" | "放回原位") => "cur".into(),
            None => return Ok(None),
        };
        let mut intent = ui(if tile { Tile } else { Float }, pane);
        if let Intent::Ui { region, .. } = &mut intent {
            if !tile {
                *region = [("右下", Region::BottomRight), ("左下", Region::BottomLeft),
                    ("右上", Region::TopRight), ("左上", Region::TopLeft),
                    ("右边", Region::Right), ("左边", Region::Left),
                    ("顶部", Region::Top), ("底部", Region::Bottom)]
                    .into_iter().find(|(word, _)| t.contains(word)).map(|(_, r)| r);
            }
        }
        return Ok(Some(intent));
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
            "放回",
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
pub(super) fn bind_quotes(text: &str, reg: &PaneRegistry) -> Result<String, String> {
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

pub(super) fn clauses(text: &str) -> String {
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
pub(in crate::ui) fn contextual(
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

pub(in crate::ui) fn local(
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
