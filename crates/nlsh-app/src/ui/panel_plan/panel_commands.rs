//! 只匹配完整的面板指令。混合任务交给正常的自然语言路由。
use nlsh_core::{AgentKind, Dir, ModelIntent, Region, UiOp};
use nlsh_layout::LayoutTree;

/// 只处理明确的标题放大或关闭请求，避免将查找失败的请求交给模型猜测编号。
pub(in crate::ui) fn title_action(
    text: &str,
    registry: &nlsh_layout::PaneRegistry,
) -> Option<Result<ModelIntent, String>> {
    let text = text.trim().trim_end_matches(['。', '！', '!']);
    if ["不要", "别", "不用", "取消"]
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        return None;
    }
    let close = text.starts_with("关闭") || text.starts_with("关掉") || text.ends_with("关掉");
    let raw = if let Some(rest) = text
        .strip_prefix("放大")
        .or_else(|| text.strip_prefix("关闭"))
        .or_else(|| text.strip_prefix("关掉"))
        .or_else(|| text.strip_prefix("最大化"))
    {
        rest
    } else {
        let rest = [
            "单独铺满窗口",
            "关掉",
            "铺满窗口",
            "放大全屏",
            "最大化",
            "放大",
            "全屏",
        ]
        .iter()
        .find_map(|suffix| text.strip_suffix(suffix))?
        .trim_end();
        let rest = ["然后", "之后", "并", "再"]
            .iter()
            .find_map(|suffix| rest.strip_suffix(suffix))
            .unwrap_or(rest)
            .trim_end_matches(['，', ',', ' ']);
        [
            "先找到",
            "找到",
            "查找",
            "找",
            "把",
            "将",
            "切换到",
            "切到",
            "选中",
        ]
        .iter()
        .find_map(|prefix| rest.strip_prefix(prefix))
        .unwrap_or(rest)
    }
    .trim();
    let explicit = text.starts_with("先找到")
        || text.starts_with('找')
        || text.starts_with("查找")
        || raw.starts_with("标题")
        || raw.starts_with(['「', '“', '"']);
    let raw = [
        "的那个面板",
        "那个面板",
        "的面板",
        "面板",
        "的那个窗口",
        "那个窗口",
        "的窗口",
        "窗口",
    ]
    .iter()
    .find_map(|suffix| raw.strip_suffix(suffix))
    .unwrap_or(raw)
    .trim();
    let query = ["标题包含", "标题为", "标题是", "标题叫", "标题"]
        .iter()
        .find_map(|prefix| raw.strip_prefix(prefix))
        .unwrap_or(raw)
        .trim();
    let quoted = [('「', '」'), ('“', '”'), ('"', '"')]
        .into_iter()
        .find_map(|(open, close)| query.strip_prefix(open)?.strip_suffix(close));
    if quoted.is_none()
        && (query.contains(['，', ',', '；', ';', '？', '?', '\n']) || query.contains("然后"))
    {
        return None;
    }
    let query = quoted.unwrap_or(query).trim();
    if query.is_empty() {
        return explicit.then(|| Err("请指定面板标题".into()));
    }
    let action = |id: nlsh_core::PaneId| ModelIntent::Ui {
        pane: id.to_string(),
        op: if close { UiOp::Close } else { UiOp::Zoom },
        target: None,
        region: None,
        dir: None,
        step: None,
    };
    if !explicit {
        if let Some(id) = nlsh_core::PaneId::parse(query) {
            return Some(
                registry
                    .get(id)
                    .map(|_| action(id))
                    .ok_or_else(|| format!("面板 {id} 不存在")),
            );
        }
    }
    let key = query.to_lowercase();
    let mut matches = registry
        .iter()
        .filter_map(|rec| {
            let title = rec.display_title().trim().to_lowercase();
            title.contains(&key).then_some((rec.id, title == key))
        })
        .collect::<Vec<_>>();
    if matches.iter().any(|(_, exact)| *exact) {
        matches.retain(|(_, exact)| *exact);
    }
    match matches.as_slice() {
        [] if !explicit => None,
        [] => Some(Err(format!("没有找到标题为「{query}」的面板"))),
        [(id, _)] => Some(Ok(action(*id))),
        _ => {
            let mut ids = matches
                .iter()
                .map(|(id, _)| id.to_string())
                .collect::<Vec<_>>();
            ids.sort();
            Some(Err(format!(
                "标题匹配多个面板 {}，请指定编号",
                ids.join("、")
            )))
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Focus(Region),
    Split(Dir),
    Zoom,
    Restore,
}

fn action(text: &str) -> Option<Action> {
    let text = text.trim().strip_prefix('先').unwrap_or(text.trim());
    let text = text.strip_prefix('再').unwrap_or(text);
    let text = if text.ends_with("分屏") {
        text.strip_prefix("在").or_else(||text.strip_prefix("放到")).unwrap_or(text)
    } else {text};
    match text {
        "最大化" | "最大化当前面板" | "放大当前面板" | "把当前面板最大化" => {
            Some(Action::Zoom)
        }
        "恢复" | "还原" | "恢复布局" | "恢复多面板布局" | "取消最大化" | "还原布局" => {
            Some(Action::Restore)
        }
        "分屏" | "右边分屏" | "向右分屏" | "往右分屏" | "右侧分屏" | "新开一个终端" => {
            Some(Action::Split(Dir::Right))
        }
        "左边分屏" | "向左分屏" | "往左分屏" | "左侧分屏" => {
            Some(Action::Split(Dir::Left))
        }
        "下边分屏" | "下侧分屏" | "下方分屏" | "下面分屏" | "向下分屏" | "往下分屏" => {
            Some(Action::Split(Dir::Down))
        }
        "上边分屏" | "上侧分屏" | "上方分屏" | "上面分屏" | "向上分屏" | "往上分屏" => {
            Some(Action::Split(Dir::Up))
        }
        _ => {
            let dest = ["切换到", "切到", "聚焦"]
                .into_iter()
                .find_map(|p| text.strip_prefix(p))?;
            Some(Action::Focus(
                match dest.strip_suffix("面板").unwrap_or(dest) {
                    "左边" | "左侧" => Region::Left,
                    "右边" | "右侧" => Region::Right,
                    "上面" | "上方" => Region::Top,
                    "下面" | "下方" => Region::Bottom,
                    "左上角" | "左上" => Region::TopLeft,
                    "左下角" | "左下" => Region::BottomLeft,
                    "右上角" | "右上" => Region::TopRight,
                    "右下角" | "右下" => Region::BottomRight,
                    _ => return None,
                },
            ))
        }
    }
}

pub(in crate::ui) fn parse(text: &str, layout: &LayoutTree) -> Option<Vec<ModelIntent>> {
    let text = text.trim_end_matches(['。', '！', '!']);
    let actions = text.replace("然后", "再").replace("接着", "再");
    let actions = actions
        .split(['，', ',', '再', '、'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(9)
        .map(action)
        .collect::<Option<Vec<_>>>()?;
    if actions.is_empty() || actions.len() > 8 {
        return None;
    }
    // 预演完整布局，后续方位引用可以指向同一句里刚创建的面板。
    let mut tree = layout.clone();
    let mut steps = Vec::new();
    for item in actions {
        let mut pane = tree.focused;
        let (op, dir) = match item {
            Action::Focus(region) => {
                let (x, y) = region.target_center();
                let mut visible = tree.clone();
                visible.zoomed = None;
                pane = visible
                    .snapshot()
                    .visible_panes
                    .into_iter()
                    .min_by(|(a, ra), (b, rb)| {
                        ra.distance_sq(x, y)
                            .total_cmp(&rb.distance_sq(x, y))
                            .then_with(|| a.cmp(b))
                    })?
                    .0;
                (UiOp::Focus, None)
            }
            Action::Zoom => (UiOp::Zoom, None),
            Action::Restore => (UiOp::Unzoom, None),
            Action::Split(dir) => (UiOp::Split, Some(dir)),
        };
        tree.apply_ui(pane, op, None, None, dir, None).ok()?;
        steps.push(ModelIntent::Ui {
            pane: pane.to_string(),
            op,
            target: None,
            region: None,
            dir,
            step: None,
        });
    }
    Some(steps)
}

pub(in crate::ui) fn mentions_agent(text: &str, agent: AgentKind) -> bool {
    let named = text
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .any(|word| AgentKind::from_name(word) == Some(agent));
    let aliases: &[&str] = match agent {
        AgentKind::Claude => &["克劳德", "可劳德"],
        AgentKind::Codex => &["扣德克斯", "口戴克斯"],
        AgentKind::Agy => &["阿吉", "小蓝"],
        AgentKind::Pi => &["派"],
        AgentKind::OpenCode => &["开放代码", "欧喷扣德"],
        AgentKind::External(_) | AgentKind::Shell => &[],
    };
    named || aliases.iter().any(|s| text.contains(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nlsh_core::PaneId;

    fn run(layout: &mut LayoutTree, text: &str) {
        for step in parse(text, layout).unwrap() {
            let ModelIntent::Ui { pane, op, dir, .. } = step else {
                panic!()
            };
            layout
                .apply_ui(PaneId::parse(&pane).unwrap(), op, None, None, dir, None)
                .unwrap();
        }
    }

    #[test]
    fn chained_operations_use_latest_layout() {
        let mut tree = LayoutTree::new();
        run(&mut tree, "右边分屏，再往下分屏");
        assert_eq!(tree.pane_count(), 3);
        run(&mut tree, "切到左边");
        run(&mut tree, "最大化");
        assert_eq!(tree.zoomed, Some(PaneId(1)));
        run(&mut tree, "恢复");
        run(&mut tree, "切到右下角");
        assert_eq!(tree.focused, PaneId(3));
        run(&mut tree, "先切换到右边面板再最大化");
        assert_eq!(tree.zoomed, Some(PaneId(2)));
    }

    #[test]
    fn zoom_by_live_title() {
        let mut reg = nlsh_layout::PaneRegistry::new();
        for i in 1..=12 {
            let mut rec = nlsh_layout::PaneRecord::new(PaneId(i), String::new());
            rec.l1_title = format!("项目{i}");
            reg.insert(rec);
        }
        let check = |reg: &nlsh_layout::PaneRegistry, text: &str, expected: &str| {
            let intent = title_action(text, reg).unwrap().unwrap();
            assert!(
                matches!(intent, ModelIntent::Ui { op: UiOp::Zoom, pane, .. } if pane == expected),
                "{text}"
            );
        };
        check(&reg, "放大「项目1」", "p1");
        check(&reg, "把 标题是项目1的面板 单独铺满窗口", "p1");
        check(&reg, "选中「项目12」那个窗口之后铺满窗口", "p12");
        check(&reg, "找标题是项目12的那个面板放大", "p12");
        let rec = reg.get_mut(PaneId(12)).unwrap();
        rec.session_title = Some("Rust，构建超时".into());
        check(&reg, "最大化「Rust，构建超时」", "p12");
        check(&reg, "放大标题包含rust的面板", "p12");
        for text in ["放大「项目12」", "找到项目并放大", "放大「」", "放大 p13"]
        {
            assert!(title_action(text, &reg).unwrap().is_err(), "{text}");
        }
        for text in [
            "不要放大项目1",
            "放大「项目1」然后关闭",
            "切到左边",
            "最大化？",
        ] {
            assert!(title_action(text, &reg).is_none(), "{text}");
        }
    }

    #[test]
    fn agent_name_must_match() {
        assert!(!mentions_agent("先切换到右边面板再最大化", AgentKind::Pi));
        assert!(!mentions_agent("放大后查看pipeline", AgentKind::Pi));
        assert!(mentions_agent(
            "先放大当前面板再启动Codex",
            AgentKind::Codex
        ));
    }

    #[test]
    fn no_partial_execution_for_unknown_or_negative_input() {
        for text in [
            "别分屏",
            "最大化？",
            "先放大当前面板再启动codex",
            "切到左边再删除文件",
        ] {
            assert!(parse(text, &LayoutTree::new()).is_none());
        }
    }
}
