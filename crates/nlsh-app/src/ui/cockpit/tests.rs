use super::*;

#[test]
fn pane_edges_track_sidebar_dock_and_banner_on_every_frame() {
    use nlsh_core::{Dir, SpawnLayout};
    let mut atlas = GlyphAtlas::new(13.5);
    let mut layout = LayoutTree::new();
    let left = PaneId(1);
    let right = layout.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, Some(left));
    let lower = layout.apply_spawn(SpawnLayout::Split, Some(Dir::Down), None, Some(right));
    let mut registry = PaneRegistry::new();
    for id in [left, right, lower] {
        registry.insert(nlsh_layout::PaneRecord::new(id, ".".into()));
    }
    registry.get_mut(lower).unwrap().agent = AgentKind::Pi;
    let mut ui = UiState { width: 1361., height: 841., ..Default::default() };
    ui.motion.enabled = true;
    let snap = layout.snapshot();
    for (sidebar, mini, banner) in [
        (252., false, false), (252., true, false), (212.6, true, true),
        (166.2, false, true), (40., false, false), (252., false, false),
    ] {
        ui.sidebar_width_anim = sidebar;
        ui.focus_target = if mini { FocusTarget::PaneTerminal(lower) } else { FocusTarget::CommandDock };
        ui.toast = banner.then(|| ("测试".into(), STATUS_GREEN, 2000));
        ui.inline_banner = banner.then(|| InlineBanner::ManualClose {
            pane: lower, reason: "关闭将终止前台任务".into(), ends_session: false,
        });
        ui.dock_result = super::super::dock_status::ResultHint::new("applied");
        let dock = if mini { DOCK_MINI_H } else { DOCK_H };
        let ws = compute_workspace_rect(ui.width, ui.height, sidebar, dock);
        ui.motion.step_workspace(0.016, false, &layout, &snap, &registry, ws);
        let out = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(),
            &TelemetrySnapshot::default(), &ui, 1000);
        let sb = out.hits.iter().find(|h| matches!(h.target, HitTarget::SidebarArea)).unwrap().rect;
        let l = ui.motion.panes[&left].rect;
        let r = ui.motion.panes[&right].rect;
        let b = ui.motion.panes[&lower].rect;
        assert_eq!(sb[0], 8.);
        assert_eq!(sb[1], TOP_BAR_H + 8.);
        assert_eq!(l[0] - sb[0] - sb[2], 8.);
        assert_eq!(r[0] - l[0] - l[2], 8.);
        assert_eq!(b[1] - r[1] - r[3], 8.);
        assert_eq!(ui.width - b[0] - b[2], 8.);
        assert_eq!(l[1], sb[1]);
        assert_eq!(r[1], sb[1]);
        let bottom = sb[1] + sb[3];
        assert_eq!(l[1] + l[3], bottom);
        assert_eq!(b[1] + b[3], bottom);
        assert_eq!(bottom, ui.height - dock);
        let drawn = |rect| out.draw_list.layers.iter().flat_map(|l| &l.rects)
            .any(|r| r.rect == rect && r.softness == 0.);
        if banner {
            for button in [HitTarget::BannerConfirm, HitTarget::BannerCancel] {
                assert!(out.hits.iter().any(|h| std::mem::discriminant(&h.target) == std::mem::discriminant(&button)
                    && h.rect[1] >= bottom && h.rect[1]+h.rect[3] <= ui.height));
            }
        }
        if banner { assert!(!drawn([8., bottom + 8., ui.width - 16., 30.])); }
        if !mini { assert!(drawn([8., ui.height - 46., ui.width - 16., 38.])); }
    }
}

#[test]
fn agent_mark_replaces_repeated_name_but_keeps_manual_titles() {
    let mut rec = nlsh_layout::PaneRecord::new(PaneId(1), ".".into());
    assert!(matches!(agent_mark(AgentKind::Shell, false), Some(AgentMark::Terminal)));
    assert!(agent_mark(AgentKind::Shell, true).is_none());
    rec.agent = AgentKind::Codex;
    rec.session_title = Some("Codex 会话".into());
    assert!(agent_mark(rec.agent, false).is_some());
    assert!(agent_mark(rec.agent, true).is_none());
    assert_eq!(session_title(&rec), None);
    rec.manual_title = Some("Codex".into());
    assert_eq!(session_title(&rec), Some("Codex"));
    rec.manual_title = None;
    rec.session_title = Some("构建失败".into());
    assert_eq!(session_title(&rec), Some("构建失败"));
}

#[test]
fn dock_highlight_requires_window_and_input_focus() {
    let mut ui = UiState::default();
    assert!(!ui.dock_focused());
    ui.focus_target = FocusTarget::CommandDock;
    assert!(ui.dock_focused());
    ui.window_focused = false;
    assert!(!ui.dock_focused());
    ui.window_focused = true;
    ui.focus_target = FocusTarget::PaneTerminal(PaneId(2));
    assert!(!ui.dock_focused());
}
use nlsh_core::{QuotaInfo, QuotaWindow};

#[test]
fn selection_normalizes_reverse_drag() {
    let sel = PaneSelection {
        pane: PaneId(1),
        start: (8, 20),
        end: (3, 5),
    };
    assert_eq!(sel.normalized_range(), ((3, 5), (8, 20)));
    assert!(!sel.is_empty());
}

#[test]
fn composition_follows_hidden_terminal_cursor_and_dock() {
    let mut atlas = GlyphAtlas::new(13.5);
    let mut layout = LayoutTree::new();
    let right = layout.apply_spawn(nlsh_core::SpawnLayout::Split, Some(nlsh_core::Dir::Right), None, None);
    let mut registry = PaneRegistry::new();
    let mut grids = HashMap::new();
    for id in [PaneId(1), right] {
        registry.insert(nlsh_layout::PaneRecord::new(id, ".".into()));
        grids.insert(id, RenderGrid { cursor_row: 3, cursor_col: 5, cursor_visible: false, ..Default::default() });
    }
    let mut ui = UiState::default();
    ui.ime_preedit = Some(("pin".into(), Some((0, 0))));
    for id in [PaneId(1), right] {
        ui.focus_target = FocusTarget::PaneTerminal(id);
        let out = render_cockpit(&mut atlas, &layout, &registry, &grids, &TelemetrySnapshot::default(), &ui, 0);
        let (_, body, cw, lh) = *out.pane_body_rects.iter().find(|r| r.0 == id).unwrap();
        assert_eq!(out.ime_cursor_rect, [body[0] + 5.*cw, body[1] + 3.*lh, 2., lh]);
    }
    ui.focus_target = FocusTarget::CommandDock;
    let out = render_cockpit(&mut atlas, &layout, &registry, &grids, &TelemetrySnapshot::default(), &ui, 0);
    assert!(out.ime_cursor_rect[1] > ui.height - DOCK_H);
}

#[test]
fn projects_keep_actions_in_help_and_offline_dock_has_no_hit_box() {
    let mut atlas=GlyphAtlas::new(13.5);
    let tree=LayoutTree::new();
    let mut panes=PaneRegistry::new();
    panes.insert(nlsh_layout::PaneRecord::new(PaneId(1),"/tmp".into()));
    let mut ui=UiState::default();
    let mut render=|ui:&UiState|render_cockpit(&mut atlas,&tree,&panes,&HashMap::new(),&TelemetrySnapshot::default(),ui,0);
    let full=render(&ui);
    ui.model_available=false;
    let off=render(&ui);
    assert!(!off.hits.iter().any(|h|matches!(h.target,HitTarget::DockArea|HitTarget::ModePill)));
    assert!(off.pane_body_rects[0].1[3]>full.pane_body_rects[0].1[3]);
    ui.projects.entries.push(("桌面".into(),1,false));
    ui.projects.selected=Some(0);
    assert!(!render(&ui).hits.iter().any(|h|matches!(h.target,HitTarget::ProjectEdit(_))));
    ui.menu_help=Some(crate::ui::menu::Menu::Projects);
    assert!(render(&ui).hits.iter().any(|h|matches!(h.target,HitTarget::ProjectEdit("n"))));
}

#[test]
fn render_cockpit_produces_hits_for_actions_and_agent_menu() {
    let mut atlas = GlyphAtlas::new(13.5);
    let mut layout = LayoutTree::new();
    let p2 = layout.apply_spawn(nlsh_core::SpawnLayout::Split, Some(nlsh_core::Dir::Right), None, None);
    let mut registry = PaneRegistry::new();
    registry.insert(nlsh_layout::PaneRecord::new(PaneId(1), "/tmp".into()));
    registry.insert(nlsh_layout::PaneRecord::new(p2, "/tmp".into()));
    let grids = HashMap::new();
    let telemetry = TelemetrySnapshot::default();
    let mut ui = UiState::default();
    ui.agent_menu_open = true;

    let out = render_cockpit(&mut atlas, &layout, &registry, &grids, &telemetry, &ui, 1000);
    assert!(out.hits.iter().any(|h| matches!(h.target, HitTarget::HelpToggle)));
    assert!(out.hits.iter().any(|h| matches!(h.target, HitTarget::PaneClose(_))));
    assert!(out.hits.iter().any(|h| matches!(h.target, HitTarget::SpawnAgent(AgentKind::Shell))));
    let menu = out.hits.iter().find(|h| matches!(h.target, HitTarget::AgentMenuOverlay)).unwrap();
    assert!(point_in_rect(Some((out.ime_cursor_rect[0], out.ime_cursor_rect[1])), menu.rect));
    assert_eq!(ui.agent_placement, AgentLaunchPlacement::Auto);
    assert_eq!(out.pane_body_rects.len(), 2);
}

#[test]
fn render_cockpit_folded_headers_clear_terminal() {
    let mut atlas = GlyphAtlas::new(13.5);
    let mut layout = LayoutTree::new();
    let p2 = layout.apply_spawn(nlsh_core::SpawnLayout::Split, Some(nlsh_core::Dir::Right), None, None);
    let _p3 = layout.apply_spawn(nlsh_core::SpawnLayout::Stack, None, None, Some(p2));
    let mut registry = PaneRegistry::new();
    registry.insert(nlsh_layout::PaneRecord::new(PaneId(1), "/tmp".into()));
    let mut r2 = nlsh_layout::PaneRecord::new(p2, "/tmp".into());
    r2.agent = AgentKind::Claude;
    registry.insert(r2);
    let mut r3 = nlsh_layout::PaneRecord::new(PaneId(3), "/tmp".into());
    r3.agent = AgentKind::Pi;
    registry.insert(r3);

    let mut telemetry = TelemetrySnapshot::default();
    for ag in AgentKind::all_agents() {
        telemetry.quotas.insert(
            *ag,
            QuotaInfo {
                provider: *ag,
                plan: "Pro".into(),
                windows: vec![QuotaWindow {
                    label: "5h".into(),
                    used_percent: 30,
                    window_minutes: 300,
                    resets_at_unix_sec: 0,
                }],
                summary: String::new(),
                updated_unix_ms: 0,
                stale: false,
            },
        );
    }

    let ui = UiState::default();
    let out = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &telemetry, &ui, 1000);
    let stack_tabs: Vec<_> = out
        .hits
        .iter()
        .filter(|h| matches!(h.target, HitTarget::StackTab(_)))
        .collect();
    assert_eq!(stack_tabs.len(), 1);
    assert!(stack_tabs.iter().all(|h| h.rect[1] < TOP_BAR_H + PANE_GAP * 2.0 + PANE_HEADER_H));
}

#[test]
fn stack_header_rows_stay_in_place_when_switching_and_zooming() {
    let mut atlas = GlyphAtlas::new(13.5);
    let mut layout = LayoutTree::new();
    let mut registry = PaneRegistry::new();
    let first = PaneId(1);
    let second = layout.apply_spawn(nlsh_core::SpawnLayout::Stack, None, None, None);
    let third = layout.apply_spawn(nlsh_core::SpawnLayout::Stack, None, None, None);
    for id in [first, second, third] {
        registry.insert(nlsh_layout::PaneRecord::new(id, "/tmp".into()));
    }
    let ui = UiState::default();
    let mut original = None;
    for zoom in [false, true] {
        if zoom {
            layout.apply_ui(first, nlsh_core::UiOp::Zoom, None, None, None, None).unwrap();
        }
        for index in [2, 0, 1, 0, 2] {
            let active = layout.cycle_stack_tab(first, index).unwrap();
            let out = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(),
                &TelemetrySnapshot::default(), &ui, 0);
            let rows = [first, second, third].map(|id| {
                out.hits.iter().find(|h| match h.target {
                    HitTarget::PaneHeader(p) => p == id && p == active,
                    HitTarget::StackTab(p) => p == id && p != active,
                    _ => false,
                }).unwrap().rect[1]
            });
            let body = out.pane_body_rects[0].1;
            assert!(rows[0] < rows[1] && rows[1] < rows[2]);
            assert!(rows[2] + PANE_HEADER_H <= body[1]);
            assert_eq!(*original.get_or_insert((rows, body)), (rows, body));
        }
    }
}

#[test]
fn render_cockpit_sidebar_squash_expand_and_agent_push_down() {
    let mut atlas = GlyphAtlas::new(13.5);
    let mut layout = LayoutTree::new();
    let p2 = layout.apply_spawn(nlsh_core::SpawnLayout::Split, Some(nlsh_core::Dir::Right), None, None);
    let mut registry = PaneRegistry::new();
    registry.insert(nlsh_layout::PaneRecord::new(PaneId(1), ".".into()));
    let mut r2 = nlsh_layout::PaneRecord::new(p2, ".".into());
    r2.agent = AgentKind::Claude;
    registry.insert(r2);

    let mut telemetry = TelemetrySnapshot::default();
    telemetry.quotas.insert(
        AgentKind::Claude,
        QuotaInfo {
            provider: AgentKind::Claude,
            plan: "Max".into(),
            windows: vec![QuotaWindow {
                label: "5h".into(),
                used_percent: 45,
                window_minutes: 300,
                resets_at_unix_sec: 0,
            }],
            summary: String::new(),
            updated_unix_ms: 0,
            stale: false,
        },
    );

    let _ = layout.apply_ui(PaneId(1), nlsh_core::UiOp::Focus, None, None, None, None);
    let mut ui = UiState {
        sidebar_expanded: true,
        shell_sidebar: crate::ui::sidebar::collect_shell_sidebar_data(std::path::Path::new(".")),
        ..Default::default()
    };

    let expanded_shell = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &telemetry, &ui, 1000);
    assert!(expanded_shell
        .hits
        .iter()
        .any(|h| matches!(h.target, HitTarget::SidebarToggle)));
    let shell_first_entry_y = expanded_shell
        .hits
        .iter()
        .find(|h| matches!(h.target, HitTarget::SidebarDirOpen(_) | HitTarget::SidebarFileSelect(_)))
        .map(|h| h.rect[1])
        .expect("Shell 侧栏应渲染目录列表");
    let exp_w = expanded_shell.pane_body_rects[0].1[2];

    // 切换到 Agent 聚焦时，顶部出现额度卡片，目录自动平滑下移
    let _ = layout.apply_ui(p2, nlsh_core::UiOp::Focus, None, None, None, None);
    let expanded_agent = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &telemetry, &ui, 1000);
    let agent_first_entry_y = expanded_agent
        .hits
        .iter()
        .find(|h| matches!(h.target, HitTarget::SidebarDirOpen(_) | HitTarget::SidebarFileSelect(_)))
        .map(|h| h.rect[1])
        .expect("Agent 聚焦时侧栏下半部分也应展示目录列表");
    assert!(
        agent_first_entry_y > shell_first_entry_y + 40.0,
        "agent_y={agent_first_entry_y} shell_y={shell_first_entry_y}"
    );

    ui.sidebar_expanded = false;
    let squashed = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &telemetry, &ui, 1000);
    assert!(squashed
        .hits
        .iter()
        .any(|h| matches!(h.target, HitTarget::SidebarToggle)));
    assert!(!squashed
        .hits
        .iter()
        .any(|h| matches!(h.target, HitTarget::SidebarDirOpen(_) | HitTarget::SidebarFileSelect(_))));
    let sq_w = squashed.pane_body_rects[0].1[2];
    assert!(sq_w > exp_w + 90.0);
    ui.sync_sidebar_width();
    assert_eq!(ui.sidebar_width_anim, SIDEBAR_SQUASHED_W);
    ui.explorer.open(&ui.shell_sidebar, 0);
    for width in [1280., 540., 360.] {
        ui.width = width;
        let transition = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &telemetry, &ui, 1000);
        ui.sync_sidebar_width();
        let open = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &telemetry, &ui, 1000);
        assert_eq!(transition.pane_grid_sizes, open.pane_grid_sizes);
        assert!(open.hits.iter().any(|h| matches!(h.target, HitTarget::SidebarDirOpen(_) | HitTarget::SidebarFileSelect(_))));
        let edge = PANE_GAP + ui.sidebar_width();
        assert!(open.hits.iter().any(|h| matches!(h.target, HitTarget::PaneBody(_))));
        assert!(open.pane_body_rects.iter().all(|(_, rect, _, _)| rect[0] >= edge + PANE_GAP));
    }
    ui.explorer.close();
    assert_eq!(ui.sidebar_target(), SIDEBAR_SQUASHED_W);
    assert!(!ui.sidebar_expanded);
}

#[test]
fn render_cockpit_keeps_pty_grid_size_pinned_during_sidebar_and_pane_animation() {
    let mut atlas = GlyphAtlas::new(13.5);
    let mut layout = LayoutTree::new();
    let p2 = layout.apply_spawn(
        nlsh_core::SpawnLayout::Split,
        Some(nlsh_core::Dir::Right),
        None,
        None,
    );
    let mut registry = PaneRegistry::new();
    registry.insert(nlsh_layout::PaneRecord::new(PaneId(1), ".".into()));
    registry.insert(nlsh_layout::PaneRecord::new(p2, ".".into()));
    let telemetry = TelemetrySnapshot::default();

    // 先获取稳态目标行列数
    let mut steady_ui = UiState {
        sidebar_expanded: true,
        sidebar_width_anim: SIDEBAR_EXPANDED_W,
        ..Default::default()
    };
    steady_ui.motion.enabled = false;
    let steady_out = render_cockpit(
        &mut atlas,
        &layout,
        &registry,
        &HashMap::new(),
        &telemetry,
        &steady_ui,
        1000,
    );

    // 模拟侧边栏展开过渡 + Swap 动画中间帧
    let mut anim_ui = UiState {
        sidebar_expanded: true,
        sidebar_width_anim: 140.0,
        ..Default::default()
    };
    anim_ui.motion.enabled = true;
    anim_ui.motion.panes.insert(
        PaneId(1),
        crate::ui::motion::PaneVisualState {
            rect: [480.0, 50.0, 380.0, 620.0],
            focus_t: 0.4,
            appear_t: 1.0,
            stack_slide_y: 0.0,
            z_boost: 0.8,
        },
    );
    anim_ui.motion.panes.insert(
        p2,
        crate::ui::motion::PaneVisualState {
            rect: [220.0, 50.0, 380.0, 620.0],
            focus_t: 0.7,
            appear_t: 1.0,
            stack_slide_y: 0.0,
            z_boost: 0.2,
        },
    );
    let anim_out = render_cockpit(
        &mut atlas,
        &layout,
        &registry,
        &HashMap::new(),
        &telemetry,
        &anim_ui,
        1016,
    );

    assert_eq!(anim_out.pane_grid_sizes, steady_out.pane_grid_sizes);
}

#[test]
#[ignore = "手动测量连续切焦、分屏拖动和缩放的 CPU 帧耗时"]
fn pane_motion_benchmark() {
    use crate::terminal::{AlacrittyVtBackend, VtBackend};
    use nlsh_core::{Dir, SpawnLayout, UiOp};
    use std::time::Instant;

    let mut atlas = GlyphAtlas::new(13.5);
    let mut layout = LayoutTree::new();
    let mut registry = PaneRegistry::new();
    let mut grids = HashMap::new();
    let mut ui = UiState {
        width: 1360.0,
        height: 840.0,
        ..Default::default()
    };
    ui.motion.enabled = true;
    for i in 1..=4 {
        if i > 1 {
            let dir = if i == 2 { Dir::Right } else { Dir::Down };
            layout.apply_spawn(
                SpawnLayout::Split,
                Some(dir),
                None,
                Some(PaneId(if i == 4 { 2 } else { 1 })),
            );
        }
        registry.insert(nlsh_layout::PaneRecord::new(PaneId(i), ".".into()));
        let mut vt = AlacrittyVtBackend::new(68, 17);
        vt.feed(
            "checking workspace / 检查编译进度 1234567890\r\n"
                .repeat(16)
                .as_bytes(),
        );
        grids.insert(PaneId(i), vt.snapshot());
    }
    let mut samples = Vec::new();
    for i in 0..330 {
        let start = Instant::now();
        let pane = PaneId(1 + (i / 12) % 4);
        if i % 12 == 0 {
            layout
                .apply_ui(pane, UiOp::Focus, None, None, None, None)
                .unwrap();
        }
        if i % 60 == 30 || i % 60 == 42 {
            let op = if i % 60 == 30 {
                UiOp::Zoom
            } else {
                UiOp::Unzoom
            };
            layout.apply_ui(pane, op, None, None, None, None).unwrap();
        }
        let drag = i % 60 < 20;
        if drag {
            layout.set_split_ratio(&[], 0.35 + (i % 20) as f32 * 0.015);
        }
        ui.motion.step_workspace(
            1.0 / 60.0,
            drag,
            &layout,
            &layout.snapshot(),
            &registry,
            [0., 0., 1100., 720.],
        );
        let out = render_cockpit(
            &mut atlas,
            &layout,
            &registry,
            &grids,
            &TelemetrySnapshot::default(),
            &ui,
            1000,
        );
        assert!(!out.pane_grid_sizes.is_empty());
        if i >= 30 {
            samples.push(start.elapsed().as_micros());
        }
    }
    samples.sort_unstable();
    eprintln!(
        "300 frames, CPU us p50={} p95={} p99={}",
        samples[149], samples[284], samples[296]
    );
}

#[test]
fn shell_caption_keeps_manual_and_command_titles() {
    let mut r=nlsh_layout::PaneRecord::new(PaneId(1),"/tmp/work/src".into());
    r.l1_title="Shell 终端".into();
    assert_eq!(session_title(&r),Some("src"));
    r.command_running=true;
    r.l1_title="cargo test".into();
    assert_eq!(session_title(&r),Some("cargo test"));
    r.manual_title=Some("后端".into());
    assert_eq!(session_title(&r),Some("后端"));
}
#[test]
fn pinned_run_returns_focus_and_preserves_preference_on_short_windows() {
    let mut ui=UiState::default();
    ui.height=840.;
    ui.runs.open=true;
    ui.runs.docked=true;
    assert!(ui.run_height()>0. && ui.run_focused());
    ui.runs.blur();
    assert!(!ui.run_focused());
    ui.height=320.;
    assert_eq!(ui.run_height(),0.);
    assert!(ui.run_focused());
    ui.height=840.;
    assert!(ui.run_height()>0.);
    ui.runs.open=false;
    assert_eq!(ui.run_height(),0.);
}

#[test]
fn sidebar_auto_collapses_on_narrow_windows_and_handoff_renders() {
    let mut ui = UiState {
        width: 1280.,
        height: 800.,
        sidebar_expanded: true,
        shell_sidebar: crate::ui::sidebar::collect_shell_sidebar_data(std::path::Path::new(".")),
        ..Default::default()
    };
    assert!(ui.sidebar_is_open());
    assert_eq!(ui.sidebar_target(), SIDEBAR_EXPANDED_W);

    // 拉窄到 720px：自动收缩，但保留宽屏展开偏好
    ui.width = 720.;
    assert!(!ui.sidebar_is_open());
    assert_eq!(ui.sidebar_target(), SIDEBAR_SQUASHED_W);
    assert!(ui.sidebar_expanded);

    // 窄屏下用户主动展开，不影响宽屏偏好
    ui.toggle_sidebar();
    assert!(ui.sidebar_is_open());
    ui.toggle_sidebar();
    assert!(!ui.sidebar_is_open());
    ui.width = 1024.;
    assert!(ui.sidebar_is_open());

    // 验证新版 Agent 交接界面渲染（宽屏与窄屏均正常）
    let mut atlas = GlyphAtlas::new(13.5);
    let mut layout = LayoutTree::new();
    let p2 = layout.apply_spawn(nlsh_core::SpawnLayout::Split, Some(nlsh_core::Dir::Right), None, Some(PaneId(1)));
    let _ = layout.apply_ui(p2, nlsh_core::UiOp::Focus, None, None, None, None);
    let mut registry = PaneRegistry::new();
    let mut r1 = nlsh_layout::PaneRecord::new(PaneId(1), ".".into());
    r1.agent = AgentKind::Shell;
    registry.insert(r1);
    let mut r2 = nlsh_layout::PaneRecord::new(p2, ".".into());
    r2.agent = AgentKind::Claude;
    r2.session_title = Some("排查登录鉴权报错".into());
    registry.insert(r2);

    let mut editor = crate::ui::project_ui::Editor::new(Some(p2), "请继续修复鉴权中间件并补单测".into());
    editor.replace = false;
    editor.handoff = Some(crate::ui::project_ui::Handoff {
        binding: nlsh_telemetry::AgentProcessBinding {
            agent: Some(AgentKind::Claude),
            ..Default::default()
        },
        source: serde_json::from_value(serde_json::json!({
            "agent": "claude",
            "session_id": "sess_8f42a9c1b03d",
            "path": "/tmp/mock-session.jsonl",
            "dev": 0,
            "ino": 0,
            "end": 0,
            "database": false
        })).unwrap(),
        inherited: 1,
        target: AgentKind::Codex,
        project: "nlsh-gui".into(),
        scroll: 0,
    });

    for (w, h) in [(1280., 800.), (390., 520.)] {
        ui.width = w;
        ui.height = h;
        ui.sync_sidebar_width();
        ui.projects.editor = Some(editor.clone());
        let out = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &TelemetrySnapshot::default(), &ui, 1000);
        assert!(!out.draw_list.layers.is_empty());
    }

    if let Ok(dir) = std::env::var("NLSH_UX_PREVIEW_DIR") {
        let out_dir = std::path::Path::new(&dir);
        let _ = std::fs::create_dir_all(out_dir);
        let clear = crate::render::theme::rgba_hex(crate::render::theme::BG_L0, 1.0);
        let clear_rgb = [clear[0] as f64, clear[1] as f64, clear[2] as f64];

        // 1. 窄屏 720x560 自动收缩侧栏
        let mut narrow_ui = UiState {
            width: 720.,
            height: 560.,
            sidebar_expanded: true,
            shell_sidebar: crate::ui::sidebar::collect_shell_sidebar_data(std::path::Path::new(".")),
            ..Default::default()
        };
        narrow_ui.sync_sidebar_width();
        let out_n = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &TelemetrySnapshot::default(), &narrow_ui, 1000);
        let (nw, nh, nrgba) = crate::render::render_offscreen_rgba(720, 560, 2.0, &mut atlas, &out_n.draw_list, clear_rgb).unwrap();
        crate::render::save_rgba_png(&out_dir.join("narrow-auto-collapse.png"), nw, nh, &nrgba).unwrap();

        // 2. 新版 Agent 交接弹窗三态（紧凑 1 行 / 5 行撑高 / 10 行上限滚动）
        let mut ho_ui = UiState {
            width: 1120.,
            height: 700.,
            sidebar_expanded: true,
            shell_sidebar: crate::ui::sidebar::collect_shell_sidebar_data(std::path::Path::new(".")),
            ..Default::default()
        };
        ho_ui.sync_sidebar_width();
        let samples = [
            ("handoff-compact.png", "请继续修复鉴权中间件并补单测".to_string()),
            ("handoff-grown.png", "背景：login 中间件在空 token 时绕过校验。\n目标：1. 补齐边界判断\n2. 保持已有错误码不变\n3. 补充回归测试\n完成后直接总结改动。".to_string()),
            ("handoff-scroll.png", (1..=10).map(|i| format!("第 {i} 行：检查鉴权流程、边界条件与回归测试用例")).collect::<Vec<_>>().join("\n")),
        ];
        for (fname, sample_text) in samples {
            let mut ed = editor.clone();
            ed.text = sample_text;
            ho_ui.projects.editor = Some(ed);
            let out_h = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &TelemetrySnapshot::default(), &ho_ui, 1000);
            let (hw, hh, hrgba) = crate::render::render_offscreen_rgba(1120, 700, 1.5, &mut atlas, &out_h.draw_list, clear_rgb).unwrap();
            crate::render::save_rgba_png(&out_dir.join(fname), hw, hh, &hrgba).unwrap();
        }
    }
}
