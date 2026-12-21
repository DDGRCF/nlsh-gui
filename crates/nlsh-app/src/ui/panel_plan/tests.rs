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

#[test]
fn float_named_pane_and_return() {
    let (mut tree, reg) = scene();
    let before = tree.all_rects();
    run("把 Codex 悬浮起来放到右下角", &mut tree, &reg).unwrap();
    let r = tree.floating.bounds(PaneId(1)).unwrap();
    assert_eq!((r.x + r.w, r.y + r.h), (1., 1.));
    run("取消悬浮", &mut tree, &reg).unwrap();
    assert_eq!(tree.all_rects(), before);
    run("把 Pi 悬浮起来，然后放大", &mut tree, &reg).unwrap();
    assert_eq!(tree.zoomed, Some(PaneId(2)));
    assert!(tree.floating.active(PaneId(2)));
}
