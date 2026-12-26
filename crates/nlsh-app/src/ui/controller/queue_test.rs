use super::*;
use winit::platform::wayland::EventLoopBuilderExtWayland;

fn submit(app: &mut CockpitApp, text: &str) {
    app.ui.focus_target = FocusTarget::CommandDock;
    app.ui.dock_text = text.into();
    app.submit_dock_input();
}

fn drain(app: &mut CockpitApp) {
    let start = Instant::now();
    while app.ui.inferring {
        app.drain_pty_and_events();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
    }
}

// Offline commands are synchronous. Inject a pending response to exercise the
// same queue and stale-layout checks as a background model worker.
fn pending_prediction(app: &mut CockpitApp, raw: &str, json: &str) {
    assert!(!app.ui.inferring);
    app.ui.inferring = true;
    app.async_tx.send(AsyncResult::BrainInfer {
        raw_input: raw.into(),
        submitted: app.layout.clone(),
        res: Ok(ModelIntent::parse(json).unwrap()),
    }).unwrap();
}

#[test]
#[ignore = "需要 Wayland 会话和 PTY"]
fn rapid_dock_submissions() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true,
        config: Some("/dev/null".into()),
        shell: Some("/bin/sh".into()),
        audit_log: Some("/dev/null".into()),
        ..Default::default()
    })
    .unwrap();
    let args = AppRuntimeArgs {
        cfg,
        cwd: std::env::current_dir().unwrap(),
        auto_exit_ms: None,
    };
    let mut app = CockpitApp::new(args, events.create_proxy()).unwrap();
    assert!(matches!(app.ui.focus_target, FocusTarget::PaneTerminal(PaneId(1))));
    app.ui.focus_target = FocusTarget::CommandDock;
    submit(&mut app, "右边分屏");
    submit(&mut app, "再往下分屏");
    assert_eq!(app.panes.len(), 3);
    // Exercise the model-enabled route without contacting an inference service.
    app.cfg.inference_port = Some(1);
    assert!(app.model_enabled());
    submit(&mut app, "把 p3 悬浮起来放到右下角");
    assert!(!app.ui.inferring && app.layout.floating.active(PaneId(3)));
    submit(&mut app, "取消悬浮");
    assert!(!app.ui.inferring && !app.layout.floating.active(PaneId(3)));
    app.cfg.inference_port = None;
    let toggle = Key::Character("p".into());
    assert!(app.picker_key(&toggle, true, false));
    assert_eq!(app.ui.picker.as_ref().and_then(|p| p.selected()), Some(PaneId(3)));
    assert!(app.picker_key(&Key::Character("x".into()), false, false));
    assert!(app.picker_key(&Key::Named(NamedKey::ArrowUp), false, false));
    assert_eq!(app.ui.picker.as_ref().and_then(|p| p.selected()), Some(PaneId(2)));
    assert!(app.picker_key(&Key::Named(NamedKey::Escape), false, false));
    assert_eq!(app.layout.focused, PaneId(3));
    assert!(matches!(app.ui.focus_target, FocusTarget::PaneTerminal(PaneId(3))));
    app.picker_key(&toggle, true, false);
    app.picker_key(&Key::Character("2".into()), false, false);
    assert!(matches!(app.ui.focus_target, FocusTarget::PaneTerminal(PaneId(2))));
    assert!(app.ui.picker.is_none());
    app.picker_key(&toggle, true, false);
    app.picker_key(&Key::Named(NamedKey::ArrowDown), false, false);
    app.picker_key(&Key::Named(NamedKey::Enter), false, false);
    assert_eq!(app.layout.focused, PaneId(3));
    app.ui.focus_target = FocusTarget::CommandDock;
    submit(&mut app, "切到左边");
    assert_eq!(app.layout.focused, PaneId(1));
    submit(&mut app, "先切换到右边面板再最大化");
    assert_eq!(app.layout.zoomed, Some(PaneId(2)));
    assert!(!app.ui.inferring);
    submit(&mut app, "恢复");
    submit(&mut app, "切到右下角");
    assert_eq!(app.layout.focused, PaneId(3));

    // 在首个模型请求尚未消费时，连发三条，以首个动作执行后的布局为准。
    pending_prediction(&mut app, "还原一下布局", r#"{"act":"UI","op":"unzoom","pane":"cur"}"#);
    for text in ["切换到右边面板", "最大化当前面板", "恢复多面板布局"] {
        submit(&mut app, text);
    }
    assert_eq!(app.dock_queue.len(), 3);
    drain(&mut app);
    assert!(app.dock_queue.is_empty());
    assert_eq!(app.layout.focused, PaneId(2));
    assert_eq!(app.layout.zoomed, None);

    pending_prediction(&mut app, "还原一下布局", r#"{"act":"UI","op":"unzoom","pane":"cur"}"#);
    submit(&mut app, "最大化");
    app.layout
        .apply_ui(PaneId(1), UiOp::Focus, None, None, None, None)
        .unwrap();
    drain(&mut app);
    assert!(app.dock_queue.is_empty());
    assert_eq!(app.layout.zoomed, None);
    assert_eq!(app.layout.focused, PaneId(1));

    pending_prediction(&mut app, "还原一下布局", r#"{"act":"UI","op":"unzoom","pane":"cur"}"#);
    submit(&mut app, "!mkdir demo");
    submit(&mut app, "切到右下角");
    drain(&mut app);
    assert!(matches!(
        app.ui.inline_banner,
        Some(InlineBanner::PendingConfirm { .. })
    ));
    assert_eq!(app.dock_queue.len(), 1);
    assert_eq!(app.layout.focused, PaneId(1));
    app.cancel_dock_queue();
    assert!(app.dock_queue.is_empty());

    // A late model response must not steal focus while the user picks a pane.
    pending_prediction(&mut app, "右边分屏", r#"{"act":"UI","op":"split","pane":"cur","dir":"right"}"#);
    submit(&mut app, "最大化");
    app.picker_key(&toggle, true, false);
    drain(&mut app);
    assert_eq!(app.panes.len(), 3);
    assert!(app.dock_queue.is_empty());
    assert_eq!(app.layout.zoomed, None);
    assert_eq!(app.ui.picker.as_ref().unwrap().selected(), Some(PaneId(1)));
    app.picker_key(&Key::Named(NamedKey::Escape), false, false);

    let mut times = Vec::new();
    for _ in 0..100 {
        for text in [
            "切换到右边面板",
            "最大化当前面板",
            "恢复多面板布局",
            "切到左边",
        ] {
            let start = Instant::now();
            submit(&mut app, text);
            times.push(start.elapsed().as_micros());
        }
    }
    assert!(!app.ui.inferring);
    assert_eq!(app.layout.focused, PaneId(1));
    assert_eq!(app.layout.zoomed, None);
    times.sort_unstable();
    eprintln!(
        "400 dock commands (us) p50={} p95={} max={}",
        times[199], times[379], times[399]
    );
    // 后台返回的分屏动作会改变焦点，随后提交的最大化应作用在新面板。
    pending_prediction(&mut app, "右边开一个新窗口", r#"{"act":"UI","op":"split","pane":"cur","dir":"right"}"#);
    submit(&mut app, "最大化");
    drain(&mut app);
    assert_eq!(app.panes.len(), 4);
    assert_eq!(app.layout.zoomed, Some(PaneId(4)));
    submit(&mut app, "恢复");

    pending_prediction(&mut app, "右边开一个新窗口", r#"{"act":"UI","op":"split","pane":"cur","dir":"right"}"#);
    submit(&mut app, "最大化");
    app.cancel_dock_queue();
    drain(&mut app);
    assert_eq!(app.panes.len(), 4);
    assert_eq!(app.layout.zoomed, None);
    assert!(app.dock_queue.is_empty());
    submit(&mut app, "切到左边");

    for (i, title) in [(1, "检查日志"), (2, "修复登录超时"), (3, "分析登录日志")] {
        app.registry.get_mut(PaneId(i)).unwrap().session_title = Some(title.into());
    }
    for (text, expected) in [
        ("把标题是修复登录超时的面板最大化", 2),
        ("找到标题包含分析的面板并放大", 3),
        ("找到「修复登录超时」，再放大", 2),
        ("把标题是分析登录日志的面板放大全屏", 3),
        ("放大「检查日志」", 1),
        ("放大标题是登录的面板", 1),
        ("放大标题是不存在的面板", 1),
    ] {
        submit(&mut app, text);
        assert!(!app.ui.inferring, "{text}");
        assert_eq!(app.layout.zoomed, Some(PaneId(expected)), "{text}");
        assert_eq!(app.layout.focused, PaneId(expected));
    }
    submit(&mut app, "恢复");
    app.registry.get_mut(PaneId(3)).unwrap().session_title = Some("检查日志".into());
    submit(&mut app, "放大「检查日志」");
    assert!(!app.ui.inferring);
    assert_eq!(app.layout.zoomed, None);

    submit(&mut app, "放大 p3");
    assert_eq!(app.layout.zoomed, Some(PaneId(3)));
    submit(&mut app, "放大 p99");
    assert_eq!(app.layout.zoomed, Some(PaneId(3)));
    assert!(!app.ui.inferring);

    submit(&mut app, "回到刚才那个");
    assert_eq!(app.layout.focused, PaneId(1));
    submit(&mut app, "放大刚才那个");
    assert_eq!(app.layout.zoomed, Some(PaneId(3)));
    assert!(!app.ui.inferring);

    submit(&mut app, "把检查日志那个窗口关掉");
    assert!(!app.ui.inferring);
    assert!(!matches!(
        app.ui.inline_banner,
        Some(InlineBanner::PendingCloseConfirm { .. })
    ));
    submit(&mut app, "先不要动p1");
    assert!(!app.ui.inferring);
    assert_eq!(app.layout.zoomed, Some(PaneId(3)));

    // 自然语言面板入口不能将命令注入任一 PTY，混合操作在第一步前就停止。
    submit(&mut app, "在 p1 执行 echo NLSH_TARGET_OK");
    assert!(!app.ui.inferring);
    assert_eq!(app.layout.focused, PaneId(3));
    let before=app.layout.root.clone();
    let mixed = r#"{"act":"SEQ","steps":[{"act":"UI","pane":"p1","op":"focus"},{"act":"UI","pane":"cur","op":"split","dir":"right"},{"act":"EXEC","pane":"cur","cmd":"echo NLSH_'MIXED_OK'"}]}"#;
    let ModelIntent::Seq { steps } = ModelIntent::parse(mixed).unwrap() else {
        unreachable!()
    };
    app.execute_intent_queue(steps, "切到 p1 再往右分屏并执行测试命令", PaneId(3));
    assert_eq!(app.layout.root,before);
    assert_eq!(app.layout.focused,PaneId(3));
    assert!(app.ui.inline_banner.is_none());
    assert!(app.dock_queue.is_empty());
    submit(&mut app,"恢复，再隐藏p2，再调出p2，再改成上下布局，然后打开通知中心");
    assert!(app.ui.notices.open);
    assert_eq!(app.layout.focused,PaneId(2));
    assert!(app.layout.hidden.is_empty());
    assert!(app.layout.snapshot().visible_panes.iter().all(|(_,r)|r.w==1.));
    app.ui.notices.open=false;
    submit(&mut app,"先往右分屏，再切到p99，然后最大化");
    assert_eq!(app.panes.len(),4);
    assert!(app.ui.toast.is_some());
    assert!(app.ui.inline_banner.is_none());
    std::thread::sleep(Duration::from_millis(150));
    app.drain_pty_and_events();
    assert!(app.panes.values().all(|rt| !rt.vt.tail_plain_text(12).join(" ").contains("NLSH_TARGET_OK")));
    app.brain.shutdown();
    app.rt.take().unwrap().shutdown_background();
}

#[test]
#[ignore = "需要 Wayland、交互式 Zsh 与本机 Pi，离线执行"]
fn real_pane_activity() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true,
        config: Some("/dev/null".into()),
        shell: Some("/bin/zsh".into()),
        audit_log: Some("/dev/null".into()),
        ..Default::default()
    }).unwrap();
    let args = AppRuntimeArgs { cfg, cwd: std::env::temp_dir(), auto_exit_ms: None };
    let mut app = CockpitApp::new(args, events.create_proxy()).unwrap();
    let p = PaneId(1);
    let wait = |app: &mut CockpitApp, agent: AgentKind, state: AgentActivity| {
        let start = Instant::now();
        loop {
            app.drain_pty_and_events();
            let rec = app.registry.get(p).unwrap();
            if rec.agent == agent && rec.activity == state {
                eprintln!("{agent:?} {state:?} after {:?}", start.elapsed());
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(9),
                "expected {agent:?} {state:?}, got {:?} {:?}", rec.agent, rec.activity);
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    app.panes[&p].pty.write_line("false");
    wait(&mut app, AgentKind::Shell, AgentActivity::Error);
    assert_eq!(app.registry.get(p).unwrap().display_title(), "退出码 1");
    app.panes[&p].pty.write_line("sleep 3");
    wait(&mut app, AgentKind::Shell, AgentActivity::Running);
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(550));
        app.drain_pty_and_events();
        assert_eq!(app.registry.get(p).unwrap().activity, AgentActivity::Running);
    }
    wait(&mut app, AgentKind::Shell, AgentActivity::Idle);
    app.panes[&p].pty.write_line("pi --offline --no-session -ne -ns");
    // Direct interactive shell commands receive the same native lifecycle channel.
    wait(&mut app, AgentKind::Pi, AgentActivity::Idle);
    assert!(app.panes[&p].pty.manual().is_some());
    app.panes[&p].pty.write_bytes(&[4]);
    wait(&mut app, AgentKind::Shell, AgentActivity::Idle);
    app.panes[&p].pty.write_line("exit 7");
    wait(&mut app, AgentKind::Shell, AgentActivity::Exited(7));

    let extra = std::env::temp_dir().join(format!("nlsh-test-{}.mjs", uuid::Uuid::new_v4()));
    std::fs::write(&extra, r#"export default function(pi) {
        pi.registerCommand("nlsh-test", {handler: async (_, ctx) => {
            await ctx.ui.confirm("Test", "Allow?");
        }});
    }"#).unwrap();
    let cmd = format!("{} --offline --no-session -ne -ns -e {}",
        app.with_pi_binding("pi".into()), shell_quote(extra.to_str().unwrap()));
    app.init_pane_runtime(p, AgentKind::Pi, &std::env::temp_dir(), &cmd).unwrap();
    wait(&mut app, AgentKind::Pi, AgentActivity::Idle);
    std::fs::remove_file(extra).unwrap();
    assert!(app.ui.notices.items.is_empty());
    app.ui.window_focused = false;
    app.panes[&p].pty.write_line("/nlsh-test");
    wait(&mut app, AgentKind::Pi, AgentActivity::WaitingConfirm);
    app.panes[&p].pty.write_bytes(&[27]);
    wait(&mut app, AgentKind::Pi, AgentActivity::Idle);
    let start = Instant::now();
    while app.ui.notices.items.is_empty() {
        app.drain_pty_and_events();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(app.ui.notices.count(), 1);
    assert_eq!(app.ui.notices.items[0].kind, notices::Kind::Confirm);
    let key = Key::Character("n".into());
    assert!(app.notice_key(&key, true, false, false));
    assert!(app.ui.notices.open);
    assert!(app.notice_key(&key, true, true, false));
    assert!(!app.ui.notices.open);
    assert_eq!(app.ui.notices.count(), 0);
    app.brain.shutdown();
    app.rt.take().unwrap().shutdown_background();
}

#[test]
#[ignore = "需要 Wayland 会话和 PTY"]
fn projects_with_live_terminals() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true, config: Some("/dev/null".into()), shell: Some("/bin/sh".into()),
        audit_log: Some("/dev/null".into()), ..Default::default()
    }).unwrap();
    let mut app = CockpitApp::new(AppRuntimeArgs{cfg,cwd:std::env::current_dir().unwrap(),auto_exit_ms:None}, events.create_proxy()).unwrap();
    submit(&mut app,"右边分屏");
    submit(&mut app,"再往下分屏");
    let pid=app.registry.get(PaneId(2)).unwrap().pid;
    submit(&mut app,"把p1和p2放到前端工程");
    assert_eq!(app.layout.all_panes(),vec![PaneId(3)]);
    assert_eq!(app.scoped_registry().iter().count(),1);
    submit(&mut app,"打开前端工程");
    assert_eq!(app.layout.pane_count(),2);
    assert_eq!(app.ui.projects.current,"前端");
    submit(&mut app,"切到p2，再最大化");
    assert_eq!(app.layout.zoomed,Some(PaneId(2)));
    submit(&mut app,"收起工程");
    assert_eq!(app.layout.focused,PaneId(3));
    submit(&mut app,"保存为工程 后端");
    assert_eq!(app.ui.projects.current,"后端");
    app.registry.get_mut(PaneId(2)).unwrap().agent=AgentKind::Pi;
    app.registry.get_mut(PaneId(3)).unwrap().agent=AgentKind::Pi;
    submit(&mut app,"最大化派");
    assert_eq!(app.layout.zoomed,Some(PaneId(3)));
    submit(&mut app,"在前端工程里最大化p3");
    assert_eq!(app.ui.projects.current,"后端");
    submit(&mut app,"在前端工程里最大化派");
    assert_eq!(app.ui.projects.current,"前端");
    assert_eq!(app.layout.zoomed,Some(PaneId(2)));
    assert_eq!(app.registry.get(PaneId(2)).unwrap().pid,pid);
    submit(&mut app,"收起工程");
    let desk=app.layout.focused;
    assert_ne!(desk,PaneId(3));
    submit(&mut app,"打开不存在工程");
    assert_eq!(app.layout.focused,desk);
    submit(&mut app,"新建工程 测试");
    assert_eq!(app.ui.projects.current,"测试");
    assert_ne!(desk,app.layout.focused);
    submit(&mut app,"右边分屏");
    assert_eq!(app.panes.len(),6);
    submit(&mut app,"打开前端工程");
    assert_eq!(app.layout.focused,PaneId(2));
    submit(&mut app,"恢复，再右边分屏");
    assert_eq!(app.panes.len(),7);
    for _ in 0..20{
        submit(&mut app,"收起工程");
        assert_eq!(app.layout.focused,desk);
        submit(&mut app,"打开前端工程");
        assert_eq!(app.layout.pane_count(),3);
    }
    app.project_menu();
    assert_eq!(app.ui.projects.entries.len(),4);
    assert_eq!(app.registry.get(PaneId(2)).unwrap().pid,pid);
    assert_eq!(app.panes.len(),7);
    let selected = app.ui.projects.selected;
    let key = |c:&str| Key::Character(c.into());
    app.project_key(&key("j"),false,false,false);
    assert_ne!(app.ui.projects.selected,selected);
    app.project_key(&key("k"),false,false,false);
    assert_eq!(app.ui.projects.selected,selected);
    app.project_key(&key("r"),false,false,false);
    app.editor_key(&key("后端"),false,false);
    app.editor_key(&Key::Named(NamedKey::Enter),false,false);
    assert!(app.ui.projects.editor.is_some());
    app.editor_key(&key("a"),true,false);
    app.editor_key(&key("改名测试"),false,false);
    app.editor_key(&Key::Named(NamedKey::Enter),false,false);
    assert_eq!(app.ui.projects.current,"改名测试");
    app.project_menu();
    app.picker_key(&key("p"),true,false);
    let id=app.ui.picker.as_ref().unwrap().selected().unwrap();
    app.picker_key(&key("j"),false,false);
    app.picker_key(&key("k"),false,false);
    assert_eq!(app.ui.picker.as_ref().and_then(|p| p.selected()),Some(id));
    app.picker_key(&key("r"),false,false);
    app.editor_key(&key("手动标题"),false,false);
    app.editor_key(&Key::Named(NamedKey::Enter),false,false);
    app.registry.get_mut(id).unwrap().set_terminal_title("Agent 原生标题");
    assert_eq!(app.registry.get(id).unwrap().display_title(),"手动标题");
    app.edit_pane(id);
    app.editor_key(&Key::Named(NamedKey::Backspace),false,false);
    app.editor_key(&Key::Named(NamedKey::Enter),false,false);
    assert_eq!(app.registry.get(id).unwrap().display_title(),"Agent 原生标题");
    assert!(app.fork_pane(desk).is_err());
    app.registry.get_mut(id).unwrap().agent=AgentKind::Shell;
    let new=app.fork_pane(id).unwrap();
    assert_ne!(app.registry.get(new).unwrap().pid,app.registry.get(id).unwrap().pid);
    assert_eq!(app.layout.focused,new);
    assert_eq!(app.registry.get(id).unwrap().cwd,app.registry.get(new).unwrap().cwd);
}

#[test]
#[ignore = "需要 Wayland 和放在 PATH 首位的临时测试程序"]
fn handoff_between_live_panes() {
    let root = PathBuf::from(std::env::var_os("NLSH_HANDOFF_FIXTURE").unwrap());
    assert!(root.starts_with("/tmp"));
    assert_eq!(std::env::split_paths(&std::env::var_os("PATH").unwrap()).next(),Some(root.clone()));
    assert_eq!(std::fs::read_to_string(root.join("codex")).unwrap(),"#!/bin/sh\nprintf '%s' \"$1\" > received\n");
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model:true,config:Some("/dev/null".into()),shell:Some("/bin/sh".into()),audit_log:Some("/dev/null".into()),..Default::default()
    }).unwrap();
    let mut app=CockpitApp::new(AppRuntimeArgs{cfg,cwd:root.clone(),auto_exit_ms:None},events.create_proxy()).unwrap();
    let id=app.layout.focused;
    assert!(app.offer_handoff(id,None,"").is_err());
    app.panes[&id].pty.write_line("claude 20 3<.claude/projects/test/source-42.jsonl");
    let limit=Instant::now()+Duration::from_secs(4);
    while app.offer_handoff(id,None,"").is_err(){
        assert!(Instant::now()<limit);
        std::thread::sleep(Duration::from_millis(25));
    }
    app.editor_key(&Key::Named(NamedKey::Escape),false,false);
    app.apply_view_op(UiOp::Picker);
    assert!(app.picker_key(&Key::Character("h".into()),false,false));
    app.editor_key(&Key::Named(NamedKey::Tab),false,false);
    app.editor_key(&Key::Named(NamedKey::Escape),false,false);
    assert!(app.ui.projects.editor.is_none());
    submit(&mut app,"右边分屏");
    let other=app.layout.focused;
    assert_ne!(id,other);
    app.registry.get_mut(id).unwrap().manual_title=Some("排查登录超时".into());
    app.registry.get_mut(other).unwrap().manual_title=Some("修复登录超时".into());
    submit(&mut app,"放大处理登录超时的那个");
    assert!(app.ui.picker.is_some());
    assert_eq!(app.layout.zoomed,None);
    app.ui.picker=None;
    app.registry.get_mut(other).unwrap().manual_title=None;
    submit(&mut app,"把本次聚焦的对话最大化");
    assert_eq!(app.layout.zoomed,Some(other));
    submit(&mut app,"还原布局");
    submit(&mut app,"放大处理登录超时的那个");
    assert_eq!(app.layout.zoomed,Some(id));
    submit(&mut app,"还原布局");
    submit(&mut app,"切回刚才那个");
    assert_eq!(app.layout.focused,other);
    submit(&mut app,"把聊过 private-marker 的那个交给 Codex");
    assert!(app.ui.inferring);
    app.layout.apply_ui(id,UiOp::Focus,None,None,None,None).unwrap();
    drain(&mut app);
    assert!(app.ui.projects.editor.is_none());
    app.layout.apply_ui(other,UiOp::Focus,None,None,None,None).unwrap();
    submit(&mut app,"把聊过 private-marker 的那个交给 Codex");
    drain(&mut app);
    assert_eq!(app.layout.focused,other);
    assert_eq!(app.ui.projects.editor.as_ref().unwrap().id,Some(id));
    let e=app.ui.projects.editor.as_mut().unwrap();
    assert_eq!(e.handoff.as_ref().unwrap().target,AgentKind::Codex);
    assert!(e.text.is_empty());
    assert_eq!(e.handoff.as_ref().unwrap().source.session_id,"source-42");
    app.editor_key(&Key::Named(NamedKey::Enter),false,false);
    assert_eq!(app.layout.pane_count(),2);
    app.editor_key(&Key::Named(NamedKey::Enter),true,false);
    assert!(app.ui.projects.editor.is_none());
    assert_eq!(app.layout.pane_count(),3);
    assert_ne!(id,app.layout.focused);
    assert!(app.layout.contains(id));
    let limit=Instant::now()+Duration::from_secs(4);
    let refs=&app.panes[&app.layout.focused].pty.sources;
    let result=nlsh_telemetry::history::read(refs,serde_json::json!({"op":"session_read"})).unwrap();
    assert_eq!(result["messages"][0]["text"],"private-marker");
    while !std::fs::read_to_string(root.join("received")).is_ok_and(|s|s.contains("source-42")){
        assert!(Instant::now()<limit);
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!std::fs::read_to_string(root.join("received")).unwrap().contains("private-marker"));
    submit(&mut app,"把p1交给星云");
    assert_eq!(app.ui.projects.editor.as_ref().unwrap().handoff.as_ref().unwrap().target,AgentKind::External("nova"));
    app.editor_key(&Key::Named(NamedKey::Escape),false,false);
    app.panes[&other].pty.write_line("nova-cli 20 3<test42.jsonl");
    let limit=Instant::now()+Duration::from_secs(4);
    while app.offer_handoff(other,Some(AgentKind::External("atlas")),"").is_err(){
        assert!(Instant::now()<limit);
        std::thread::sleep(Duration::from_millis(25));
    }
    let source=&app.ui.projects.editor.as_ref().unwrap().handoff.as_ref().unwrap().source;
    assert_eq!(source.session_id,"test42");
    let result=nlsh_telemetry::history::read(std::slice::from_ref(source),serde_json::json!({"op":"session_read"})).unwrap();
    assert_eq!(result["messages"][0]["text"],"generic marker");
    app.editor_key(&Key::Named(NamedKey::Enter),true,false);
    while !std::fs::read_to_string(root.join("atlas-result")).is_ok_and(|s|s.contains("test42") && s.contains("nova") && !s.contains("generic marker")){
        assert!(Instant::now()<limit);
        std::thread::sleep(Duration::from_millis(25));
    }
    let recipient = app.layout.focused;
    wait_closed(&mut app, recipient);
    assert!(app.layout.contains(other));
    assert!(app.layout.contains(id));
}

#[test]
#[ignore = "用隔离的 Wayland 和替身 CLI 验证指令栏到真实 PTY"]
fn spawn_from_dock() {
    let dir = PathBuf::from(std::env::var("NLSH_SPAWN_FIXTURE").unwrap());
    assert_eq!(std::env::split_paths(&std::env::var_os("PATH").unwrap()).next(), Some(dir.clone()));
    for name in ["claude", "codex", "pi", "opencode", "agy"] {
        assert!(dir.join(name).is_file());
    }
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true,
        config: Some("/dev/null".into()),
        shell: Some("/bin/sh".into()),
        audit_log: Some("/dev/null".into()),
        ..Default::default()
    })
    .unwrap();
    let args = AppRuntimeArgs {
        cfg,
        cwd: dir.clone(),
        auto_exit_ms: None,
    };
    let mut app = CockpitApp::new(args, events.create_proxy()).unwrap();
    let original = app.layout.focused;
    pending_prediction(&mut app, "打开pi", r#"{"act":"SPAWN","layout":"current","agent":"pi"}"#);
    submit(&mut app, "最大化");
    drain(&mut app);
    assert!(app.panes.contains_key(&original));
    assert_ne!(app.layout.focused, original);
    assert_eq!(app.layout.zoomed, Some(app.layout.focused));
    submit(&mut app, "恢复");
    for name in ["Claude Code", "Codex", "Pi", "OpenCode", "Antigravity"] {
        let count = app.panes.len();
        submit(&mut app, &format!("创建一个 {name}，把它放到最大"));
        assert_eq!(app.panes.len(), count + 1, "{name}");
        let first = app.layout.focused;
        assert_eq!(app.layout.zoomed, Some(first));
        submit(&mut app, &format!("创建 {name} 放在左边布局"));
        assert_eq!(app.panes.len(), count + 2, "{name}");
        assert_eq!(app.layout.zoomed, None);
        let rects = app.layout.all_rects();
        assert!(rects[&app.layout.focused].x < rects[&first].x);
    }
    for _ in 0..100 {
        if std::fs::read_to_string(dir.join("invoked")).unwrap_or_default().lines().count() >= 11 { break; }
        std::thread::sleep(Duration::from_millis(20));
    }
    let calls = std::fs::read_to_string(dir.join("invoked")).unwrap();
    for name in ["claude", "codex", "pi", "opencode", "agy"] {
        assert_eq!(calls.lines().filter(|s| *s == name).count(), if name == "pi" { 3 } else { 2 }, "{calls}");
    }
}

#[test]
#[ignore = "需要 Wayland 会话和 PTY"]
fn pane_shortcuts_and_ime() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true,
        config: Some("/dev/null".into()),
        shell: Some("/bin/sh".into()),
        audit_log: Some("/dev/null".into()),
        ..Default::default()
    })
    .unwrap();
    let args = AppRuntimeArgs {
        cfg,
        cwd: std::env::current_dir().unwrap(),
        auto_exit_ms: None,
    };
    let mut app = CockpitApp::new(args, events.create_proxy()).unwrap();
    assert!(matches!(app.ui.focus_target, FocusTarget::PaneTerminal(PaneId(1))));
    let key = |s:&str| Key::Character(s.into());
    app.mods = ModifiersState::CONTROL;
    assert!(!app.pane_direction_key(&key("w"), false));
    app.split_shell(Some(Dir::Right));
    assert_eq!(app.panes.len(),2);
    app.mods = ModifiersState::ALT | ModifiersState::SHIFT;
    assert!(app.pane_direction_key(&key("J"),false));
    assert_eq!(app.layout.snapshot().all_rects[&PaneId(2)].x,0.5);
    assert!(app.pane_direction_key(&key("H"),false));
    assert!(app.pane_direction_key(&key("L"),true));
    assert_eq!(app.layout.snapshot().all_rects[&PaneId(2)].x,0.);
    app.mods=ModifiersState::ALT;
    assert!(app.pane_direction_key(&key("l"),false));
    assert_eq!(app.layout.focused,PaneId(1));
    app.split_shell(Some(Dir::Down));
    assert_eq!(app.panes.len(),3);
    assert!(app.pane_direction_key(&key("k"),false));
    assert_eq!(app.layout.focused,PaneId(1));
    app.toggle_zoom();
    assert_eq!(app.layout.zoomed,Some(PaneId(1)));
    app.toggle_zoom();
    assert_eq!(app.layout.zoomed,None);
    app.mods=ModifiersState::empty();
    app.sync_ime();
    assert_eq!(app.ime_target, Some((Surface::Workspace, FocusTarget::PaneTerminal(PaneId(1)))));
    app.mods = ModifiersState::ALT;
    assert!(app.explorer_key(&key("e"), true, false, false));
    assert_eq!(app.surface(), Surface::Explorer);
    assert!(app.explorer_key(&key("2"), true, false, false));
    assert_eq!(app.input_target(), Some((Surface::Workspace, FocusTarget::PaneTerminal(PaneId(2)))));
    assert!(app.explorer_key(&key("e"), true, false, false));
    assert!(app.explorer_key(&key("l"), true, false, false));
    assert_eq!(app.input_target(), Some((Surface::Workspace, FocusTarget::PaneTerminal(PaneId(1)))));
    app.mods = ModifiersState::empty();
    app.toggle_launcher();
    assert_eq!(app.input_target(), Some((Surface::Launcher, FocusTarget::CommandDock)));
    app.launcher_input("jhkl");
    app.launcher_step(1);
    app.launcher_key(&Key::Named(NamedKey::Enter), false);
    assert!(app.ui.agent_choices.is_empty() && app.ui.agent_menu_open);
    app.toggle_launcher();
    app.ui.ime_preedit = Some(("zhong".into(), None));
    app.choose_pane(PaneId(2));
    app.sync_ime();
    assert!(app.ui.ime_preedit.is_none());
    assert_eq!(app.ime_target, Some((Surface::Workspace, FocusTarget::PaneTerminal(PaneId(2)))));
    app.ui.focus_target = FocusTarget::CommandDock;
    app.sync_ime();
    assert_eq!(app.ime_target, Some((Surface::Workspace, FocusTarget::CommandDock)));
}

#[test]
#[ignore = "需要 Wayland 会话和 PTY"]
fn picker_multi_digit_live() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true,
        config: Some("/dev/null".into()),
        shell: Some("/bin/sh".into()),
        audit_log: Some("/dev/null".into()),
        ..Default::default()
    })
    .unwrap();
    let args = AppRuntimeArgs {
        cfg,
        cwd: std::env::current_dir().unwrap(),
        auto_exit_ms: None,
    };
    let mut app = CockpitApp::new(args, events.create_proxy()).unwrap();
    assert!(matches!(app.ui.focus_target, FocusTarget::PaneTerminal(PaneId(1))));
    let key = |s: &str| Key::Character(s.into());
    let enter = Key::Named(NamedKey::Enter);
    let escape = Key::Named(NamedKey::Escape);
    // Leave a real gap in the PTY id sequence without spawning ten shells.
    for _ in 2..12 { app.layout.alloc_id(); }
    app.split_shell(Some(Dir::Right));
    assert_eq!(app.layout.focused, PaneId(12));
    app.split_shell(Some(Dir::Down));
    assert_eq!(app.layout.focused, PaneId(13));
    app.toggle_zoom();
    app.picker_key(&key("p"), true, false);
    app.picker_key(&key("1"), false, false);
    assert_eq!(app.layout.focused, PaneId(13));
    app.picker_key(&key("1"), false, true);
    app.picker_key(&key("9"), false, false);
    app.picker_key(&enter, false, false);
    app.picker_key(&key("f"), false, false);
    assert!(app.ui.picker.is_some());
    assert_eq!(app.panes.len(), 3);
    app.picker_key(&Key::Named(NamedKey::Backspace), false, false);
    app.picker_key(&key("2"), false, false);
    assert_eq!(app.layout.zoomed, Some(PaneId(13)));
    app.picker_key(&enter, false, false);
    assert_eq!(app.layout.zoomed, Some(PaneId(12)));
    assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(PaneId(12)));
    app.picker_key(&key("p"), true, false);
    app.picker_key(&key("1"), false, false);
    app.picker_key(&escape, false, false);
    assert_eq!(app.layout.focused, PaneId(12));
    app.picker_key(&key("p"), true, false);
    app.picker_key(&key("1"), false, false);
    app.picker_key(&enter, false, false);
    assert_eq!(app.layout.focused, PaneId(1));

    for n in [12,13] { app.registry.get_mut(PaneId(n)).unwrap().agent = AgentKind::Pi; }
    submit(&mut app, "打开 Pi 那一格给我看");
    assert_eq!(app.layout.focused, PaneId(1));
    let picker = app.ui.picker.as_ref().unwrap();
    assert!(!picker.contains(PaneId(1)));
    assert_eq!(picker.selected(), Some(PaneId(12)));
    app.picker_key(&key("j"), false, false);
    app.picker_key(&enter, false, false);
    assert_eq!(app.layout.zoomed, Some(PaneId(13)));
    assert_eq!(app.panes.len(), 3);
    app.picker_key(&key("p"), true, false);
    app.picker_key(&key("1"), false, false);
    app.picker_key(&key("2"), false, false);
    app.panes[&PaneId(12)].pty.write_line("exit");
    wait_closed(&mut app, PaneId(12));
    app.picker_key(&enter, false, false);
    assert_eq!(app.layout.focused, PaneId(13));
    assert!(app.ui.picker.as_ref().unwrap().selected().is_none());
    app.picker_key(&escape, false, false);
    app.picker_key(&key("p"), true, false);
    app.picker_key(&key("j"), false, false);
    assert_eq!(app.ui.picker.as_ref().unwrap().selected(), Some(PaneId(1)));
    app.panes[&PaneId(1)].pty.write_line("exit");
    wait_closed(&mut app, PaneId(1));
    app.picker_key(&enter, false, false);
    assert!(app.ui.picker.as_ref().unwrap().selected().is_none());
    app.picker_key(&key("j"), false, false);
    assert_eq!(app.ui.picker.as_ref().unwrap().selected(), Some(PaneId(13)));
}

#[test]
#[ignore = "需要 Wayland 会话和 PTY"]
fn zoom_tabs_live() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true,
        config: Some("/dev/null".into()),
        shell: Some("/bin/sh".into()),
        audit_log: Some("/dev/null".into()),
        ..Default::default()
    })
    .unwrap();
    let args = AppRuntimeArgs {
        cfg,
        cwd: std::env::current_dir().unwrap(),
        auto_exit_ms: None,
    };
    let mut app = CockpitApp::new(args, events.create_proxy()).unwrap();
    assert!(matches!(app.ui.focus_target, FocusTarget::PaneTerminal(PaneId(1))));
    app.split_shell(Some(Dir::Right));
    app.split_shell(Some(Dir::Down));
    let before = app.layout.all_rects();
    app.toggle_zoom();
    let render = |app: &mut CockpitApp, width| {
        app.ui.width = width;
        let out = render_cockpit(&mut app.atlas, &app.layout, &app.registry, &HashMap::new(),
            &app.telemetry_snap, &app.ui, 0);
        app.hits = out.hits;
    };
    let click = |app: &mut CockpitApp, matches: fn(&HitTarget) -> bool| {
        let r = app.hits.iter().find(|hit| matches(&hit.target)).expect("可点击的标签").rect;
        app.handle_click((r[0]+r[2]/2.,r[1]+r[3]/2.));
    };
    render(&mut app, 1360.);
    assert_eq!(app.hits.iter().filter(|h| matches!(h.target,HitTarget::TopPanePill(_))).count(), 3);
    click(&mut app, |h| matches!(h,HitTarget::TopPanePill(PaneId(1))));
    assert_eq!(app.layout.zoomed, Some(PaneId(1)));
    assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(PaneId(1)));
    // Navigation follows the underlying geometry and preserves zoom.
    app.mods = ModifiersState::ALT;
    assert!(app.pane_direction_key(&Key::Character("l".into()), false));
    assert_ne!(app.layout.focused, PaneId(1));
    assert_eq!(app.layout.zoomed, Some(app.layout.focused));
    assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(app.layout.focused));
    assert!(app.pane_direction_key(&Key::Character("h".into()), false));
    assert_eq!(app.layout.zoomed, Some(PaneId(1)));
    app.mods = ModifiersState::empty();
    render(&mut app, 460.);
    click(&mut app, |h| matches!(h,HitTarget::PaneList(id) if id.0!=1));
    assert!(app.ui.picker.is_some());
    app.picker_key(&Key::Character("2".into()),false,false);
    assert_eq!(app.layout.zoomed, Some(PaneId(2)));
    render(&mut app, 1360.);
    click(&mut app, |h| matches!(h,HitTarget::PaneZoom(PaneId(2))));
    assert_eq!(app.layout.zoomed, None);
    assert_eq!(app.layout.all_rects(), before);
    assert_eq!(app.panes.len(), 3);
    app.ui.focus_target = FocusTarget::CommandDock;
    app.ui.ime_preedit = Some(("pin".into(), None));
    render(&mut app, 1360.);
    click(&mut app, |h| matches!(h, HitTarget::PaneHeader(PaneId(1))));
    assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(PaneId(1)));
    assert!(app.ui.ime_preedit.is_none());
    app.reorder = None;
    app.layout.apply_ui(PaneId(3), UiOp::Hide, None, None, None, None).unwrap();
    app.toggle_zoom();
    app.choose_pane(PaneId(3));
    assert_eq!(app.layout.zoomed, Some(PaneId(3)));
    assert!(app.layout.hidden.is_empty());
    assert_eq!(app.panes.len(), 3);
    // A stale click cannot split the current pane in place of a closed one.
    app.hits = vec![HitRegion { rect: [0., 0., 20., 20.], target: HitTarget::PaneSplitRight(PaneId(99)) }];
    app.handle_click((10., 10.));
    assert_eq!(app.panes.len(), 3);
    assert_eq!(app.layout.focused, PaneId(3));

    // Deliver two mouse events against the same frame. Only an open
    // launcher can start a process, even if a stale hit region remains.
    app.toggle_launcher();
    app.hits = vec![HitRegion { rect: [0., 0., 20., 20.], target: HitTarget::SpawnAgent(AgentKind::Shell) }];
    app.handle_click((10., 10.));
    app.handle_click((10., 10.));
    assert_eq!(app.panes.len(), 4);
    assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(app.layout.focused));
    app.hits = vec![HitRegion { rect: [0., 0., 20., 20.], target: HitTarget::PaneSplitRight(PaneId(1)) }];
    app.handle_click((10., 10.));
    app.handle_click((10., 10.));
    assert_eq!(app.panes.len(), 5);
}

fn wait_closed(app: &mut CockpitApp, id: PaneId) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.panes.contains_key(&id) {
        app.drain_pty_and_events();
        assert!(Instant::now() < deadline, "{id} still owns a PTY");
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(app.registry.get(id).is_none());
    assert!(!app.layout.contains(id));
    assert!(app.project_for(id).is_none());
    assert!(!app.ui.locked_panes.contains(&id));
}

#[test]
#[ignore = "需要 Wayland 和真实 PTY，不会调用外部助手"]
fn exit_retires_only_the_owning_pane() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true,
        config: Some("/dev/null".into()),
        shell: Some("/bin/sh".into()),
        audit_log: Some("/dev/null".into()),
        ..Default::default()
    })
    .unwrap();
    let cwd = std::env::current_dir().unwrap();
    let args = AppRuntimeArgs {
        cfg,
        cwd: cwd.clone(),
        auto_exit_ms: None,
    };
    let mut app = CockpitApp::new(args, events.create_proxy()).unwrap();
    let root = app.layout.focused;
    app.split_shell(None);
    let shell = app.layout.focused;
    let shell_pid = app.panes[&shell].pty.child_pid;

    app.split_shell(Some(Dir::Down));
    let manual = app.layout.focused;
    app.ui.ime_preedit = Some(("pin".into(), None));
    app.request_close_pane(manual);
    assert_eq!(app.layout.focused, shell);
    assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(shell));
    assert!(app.ui.ime_preedit.is_none());
    assert_eq!(app.panes[&shell].pty.child_pid, shell_pid);

    // A foreground command exiting must not close its parent shell.
    fn wait_for_prompt(app: &mut CockpitApp, id: PaneId) {
        // A Ctrl-D sent before Bash enables readline is consumed by the tty line discipline.
        app.panes[&id].pty.write_line("printf 'SHELL-%s\\n' READY");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.drain_pty_and_events();
            let lines = app.panes[&id].vt.tail_plain_text(10);
            if lines.iter().any(|s| s.trim() == "SHELL-READY") {
                break;
            }
            assert!(Instant::now() < deadline, "shell not ready: {lines:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    app.panes[&shell].pty.write_line("/bin/sh -c 'exit 7'");
    wait_for_prompt(&mut app, shell);

    for kind in [SpawnLayout::Split, SpawnLayout::Stack] {
        let id = app
            .spawn_pane_with(
                kind,
                None,
                None,
                Some(shell),
                AgentKind::Pi,
                &cwd,
                "/bin/sh -c 'exit 0'",
            )
            .unwrap();
        app.ui.locked_panes.insert(id);
        app.layout
            .apply_ui(id, UiOp::Zoom, None, None, None, None)
            .unwrap();
        wait_closed(&mut app, id);
        assert_eq!(app.layout.zoomed, None);
        assert_eq!(app.layout.focused, shell);
        assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(shell));
        assert_eq!(app.panes[&shell].pty.child_pid, shell_pid);
    }

    // Failed direct launches keep the live shell. A successful replacement
    // must ignore even late output from that shell and never echo its argv.
    assert!(app.spawn_in_current_pane(shell, AgentKind::Pi, &cwd, "/nonexistent/nlsh-agent", "").is_err());
    assert_eq!(app.panes[&shell].pty.child_pid, shell_pid);
    app.spawn_in_current_pane(shell, AgentKind::Pi, &cwd, "/bin/sh -c 'printf READY; read line; exit 7'", "")
        .unwrap();
    assert_ne!(app.panes[&shell].pty.child_pid, shell_pid);
    app.pty_tx.try_send(PtyMsg {
        pane_id: shell, child_pid: shell_pid, bytes: b"OLD-PROMPT".to_vec(), eof: false, osc_events: vec![],
    }).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.drain_pty_and_events();
        let text = app.panes[&shell].vt.tail_plain_text(10).join("");
        if text.contains("READY") {
            assert_eq!(text.trim(), "READY");
            break;
        }
        assert!(Instant::now() < deadline, "agent not ready: {text:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    app.panes[&shell].pty.write_line("done");
    wait_closed(&mut app, shell);
    assert_eq!(app.layout.focused, root);

    app.split_shell(None);
    let hidden = app.layout.focused;
    app.layout
        .apply_ui(hidden, UiOp::Hide, None, None, None, None)
        .unwrap();
    app.panes[&hidden].pty.write_line("exit");
    wait_closed(&mut app, hidden);
    assert!(app.layout.hidden.is_empty());

    submit(&mut app, "新建工程 测试");
    let parked = app.layout.focused;
    submit(&mut app, "收起工程");
    assert_eq!(app.layout.focused, root);
    app.panes[&parked].pty.write_line("exit");
    wait_closed(&mut app, parked);
    assert_eq!(app.layout.focused, root);
    assert!(app
        .project_list()
        .iter()
        .any(|(name, _, cold)| name == "测试" && *cold));

    submit(&mut app, "打开测试工程");
    let restored = app.layout.focused;
    assert_ne!(restored, parked);
    assert_ne!(restored, root);
    wait_for_prompt(&mut app, restored);
    app.panes[&restored].pty.write_bytes(&[4]);
    wait_closed(&mut app, restored);
    assert_eq!(app.layout.focused, root);
    assert_eq!(app.panes.len(), 1);
}

#[test]
#[ignore = "需要 Wayland 会话和 PTY"]
fn layout_history_preserves_live_sessions() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true,
        config: Some("/dev/null".into()),
        shell: Some("/bin/bash".into()),
        audit_log: Some("/dev/null".into()),
        ..Default::default()
    }).unwrap();
    let args = AppRuntimeArgs {
        cfg,
        cwd: std::env::current_dir().unwrap(),
        auto_exit_ms: None,
    };
    let mut app = CockpitApp::new(args, events.create_proxy()).unwrap();
    let first = app.layout.focused;
    app.split_shell(None);
    let second = app.layout.focused;
    let pid = app.panes[&second].pty.child_pid.unwrap();
    app.panes[&second].pty.write_line("sleep 30");
    let deadline = Instant::now() + Duration::from_secs(6);
    while !nlsh_telemetry::proc_bind::foreground_command(pid) {
        assert!(Instant::now() < deadline);
        app.drain_pty_and_events();
        std::thread::sleep(Duration::from_millis(10));
    }
    app.navigate_layout(false);
    assert_eq!(app.layout.focused, first);
    assert_eq!(app.layout.hidden, [second]);
    assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(first));
    submit(&mut app, "新建工程 回退测试");
    assert_eq!(app.ui.projects.current, "回退测试");
    app.split_shell(None);
    let other = app.layout.focused;
    app.navigate_layout(false);
    assert_eq!(app.layout.hidden, [other]);
    submit(&mut app, "收起工程");
    app.navigate_layout(true);
    assert_eq!(app.layout.focused, second);
    assert_eq!(app.panes[&second].pty.child_pid, Some(pid));
    assert!(nlsh_telemetry::proc_bind::foreground_command(pid));
    assert!(!app.layout.contains(other));
    app.request_close_pane(second);
    assert!(app.manual_close_pending());
    app.cancel_dock_queue();
    assert!(nlsh_telemetry::proc_bind::foreground_command(pid));
    app.request_close_pane(second);
    app.confirm_inline_banner(false);
    assert_eq!(app.layout.focused, first);
    assert!(app.layout.undo_layout().is_none());
    app.request_close_pane(first);
    assert_eq!(app.ui.projects.current, "回退测试");
    app.navigate_layout(true);
    assert_eq!(app.layout.focused, other);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "需要 Wayland、Linux /proc 和真实 PTY"]
fn slow_closes_release_the_layout_before_reaping() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_any_thread(true);
    let events = builder.build().unwrap();
    let cfg = AppConfig::load(&nlsh_core::LoadOverrides {
        no_model: true,
        config: Some("/dev/null".into()),
        shell: Some("/bin/sh".into()),
        audit_log: Some("/dev/null".into()),
        ..Default::default()
    }).unwrap();
    let cwd = std::env::current_dir().unwrap();
    let args = AppRuntimeArgs { cfg, cwd: cwd.clone(), auto_exit_ms: None };
    let mut app = CockpitApp::new(args, events.create_proxy()).unwrap();
    let first = app.layout.focused;
    let mut slow = Vec::new();
    for _ in 0..4 {
        let id = app.layout.apply_spawn(SpawnLayout::Split, None, None, None);
        let argv = vec![
            "/bin/sh".to_owned(), "-c".to_owned(),
            "trap '' HUP; printf 'SLOW-READY\\n'; exec sleep 15".to_owned(),
        ];
        app.init_with_agent(id, AgentKind::Shell, &cwd, "", &argv, vec![]).unwrap();
        slow.push((id, app.panes[&id].pty.child_pid.unwrap()));
    }
    app.activate_terminal();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !slow.iter().all(|(id, _)| app.panes[id].vt.tail_plain_text(6).join("").contains("SLOW-READY")) {
        app.drain_pty_and_events();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let start = Instant::now();
    for &(id, _) in slow.iter().rev() {
        assert_eq!(app.layout.focused, id);
        app.finish_manual_close(id, false);
        assert!(!app.panes.contains_key(&id) && !app.layout.contains(id));
        assert!(app.registry.get(id).is_none());
    }
    let removed = start.elapsed();
    assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(first));
    let alive = |pid| PathBuf::from(format!("/proc/{pid}")).exists();
    assert!(slow.iter().any(|&(_, pid)| alive(pid)), "cleanup blocked the UI for {removed:?}");
    app.split_shell(None);
    let fresh = app.layout.focused;
    assert!(slow.iter().all(|&(id, _)| id != fresh));
    for &(id, _) in &slow {
        for eof in [false, true] {
            app.pty_tx.try_send(PtyMsg {
                pane_id: id, child_pid: None, bytes: b"STALE-OUTPUT".to_vec(), eof, osc_events: vec![],
            }).unwrap();
        }
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    while slow.iter().any(|&(_, pid)| alive(pid)) {
        app.drain_pty_and_events();
        assert!(Instant::now() < deadline, "unreaped PTY");
        std::thread::sleep(Duration::from_millis(5));
    }
    app.drain_pty_and_events();
    eprintln!("four slow panes: removed {removed:?}, reaped {:?}", start.elapsed());
    assert_eq!(app.panes.len(), 2);
    assert_eq!(app.ui.focus_target, FocusTarget::PaneTerminal(fresh));
    assert!(!app.panes[&fresh].vt.tail_plain_text(24).join("").contains("STALE-OUTPUT"));
}
