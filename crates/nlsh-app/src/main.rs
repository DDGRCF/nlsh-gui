mod peer;
mod remote;
mod render;
mod session;
mod startup;
mod terminal;
mod ui;

use anyhow::Result;
use clap::Parser;
use nlsh_brain::{
    build_env_prefix, BrainHandle,
};
use nlsh_core::{
    AgentActivity, AgentKind, AppConfig, ContextUsage, Dir, EnvSnapshot, FocusTarget, InputMode,
    LoadOverrides, ModelIntent, PaneId, QuotaInfo, QuotaWindow, SpawnLayout, SpawnMode, UiOp,
};
use nlsh_layout::registry::now_unix_ms;
use nlsh_layout::{LayoutTree, PaneRecord, PaneRegistry};
use nlsh_policy::{
    build_agent_launch_cmd, classify_input, load_shell_aliases, validate, DispatchDecision,
    Policy, Registry, Verdict,
};
use nlsh_telemetry::{PaneProbeInput, TelemetryService, TelemetrySnapshot};
use render::{render_offscreen_rgba, save_rgba_png, theme, GlyphAtlas};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use terminal::{AlacrittyVtBackend, OscEvent, PanePty, PtyMsg, VtBackend};
use tokio::runtime::Runtime;
use ui::cockpit::{
    render_cockpit, AgentLaunchPlacement, InlineBanner, LiveRouteHint, PaneSelection, UiState,
};

#[derive(Parser, Debug)]
#[command(name = "nlsh-gui", args_conflicts_with_subcommands = true, version, about = "纯端侧自然语言多面板终端与 Multi-Agent 指挥舱")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// 无图形远程宿主控制，供 SSH 通道使用
    #[arg(long, group="control",value_parser=["open","attach","serve","list","quit","protocol","workspace","resume"])]
    remote_service:Option<String>,
    /// 打开或接回指定会话
    #[arg(long, default_value = "main")]
    session: String,
    /// 对已有会话发送 JSON 请求，例如 --agent '{"op":"state"}'，- 表示从标准输入读取
    #[arg(long, group = "control")]
    agent: Option<String>,
    /// 列出当前图形会话的运行实例
    #[arg(long, group = "control")]
    list_sessions: bool,
    /// 只接回已有会话
    #[arg(long, group = "control")]
    attach: bool,
    /// 关闭窗口，保持后台任务
    #[arg(long, group = "control")]
    detach: bool,
    /// 显示宿主进程、窗口状态和面板数
    #[arg(long, group = "control")]
    status: bool,
    /// 彻底结束指定会话和所有面板
    #[arg(long, group = "control")]
    quit: bool,
    /// 前台独立运行，关闭窗口时结束进程
    #[arg(long, conflicts_with = "control")]
    no_persist: bool,
    #[arg(long, hide = true, conflicts_with = "control")]
    session_host: bool,
    #[arg(long, env = "NLSH_GUI_MODEL")]
    model: Option<PathBuf>,
    /// 使用 127.0.0.1 上的本地对话推理服务
    #[arg(long, env = "NLSH_GUI_INFERENCE_PORT", conflicts_with_all = ["model", "no_model", "compat_v8"])]
    inference_port: Option<u16>,
    #[arg(long)]
    compat_v8: bool,
    #[arg(long)]
    no_model: bool,
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(long)]
    cwd: Option<PathBuf>,
    #[arg(long)]
    n_gpu_layers: Option<u32>,
    #[arg(long)]
    ascii_icons: bool,
    #[arg(long)]
    smoke_test: bool,
    #[arg(long)]
    auto_exit_ms: Option<u64>,
    #[arg(long)]
    render_preview: Option<PathBuf>,
}

fn run_smoke_test(cfg: AppConfig, cwd: PathBuf) -> Result<()> {
    println!("[1/5] 检查配置与五层策略、工具注册表...");
    let policy = Policy::load(&cfg.policy_path);
    let registry = Registry::load_for_policy(&cfg.policy_path);
    let aliases = load_shell_aliases();
    assert!(!policy.blacklist.commands.is_empty());
    assert!(registry.entries.iter().any(|e| e.id == "agent_codex"));
    println!("  OK: 加载 tools.d 条目 {} 项, aliases {} 项", registry.entries.len(), aliases.len());

    println!("[2/5] 验证多面板 PTY + 非侵入 OSC Hook + AlacrittyVtBackend...");
    let (tx, rx) = mpsc::sync_channel::<PtyMsg>(128);
    let p1 = PanePty::spawn(PaneId(1), &cfg.shell, &cwd, 80, 24, tx.clone(), None)?;
    let p2 = PanePty::spawn(PaneId(2), &cfg.shell, &cwd, 80, 24, tx, None)?;
    let mut vt1 = AlacrittyVtBackend::new(80, 24);
    let mut vt2 = AlacrittyVtBackend::new(80, 24);
    p1.write_line("echo NLSH_P1_READY");
    p2.write_line("echo NLSH_P2_READY");

    let mut seen_p1 = false;
    let mut seen_p2 = false;
    let mut seen_cwd = false;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline && !(seen_p1 && seen_p2 && seen_cwd) {
        while let Ok(msg) = rx.try_recv() {
            for ev in &msg.osc_events {
                if matches!(ev, OscEvent::CwdChanged(_)) {
                    seen_cwd = true;
                }
            }
            if msg.pane_id == PaneId(1) {
                vt1.feed(&msg.bytes);
                if vt1.tail_plain_text(10).iter().any(|l| l.contains("NLSH_P1_READY")) {
                    seen_p1 = true;
                }
            } else if msg.pane_id == PaneId(2) {
                vt2.feed(&msg.bytes);
                if vt2.tail_plain_text(10).iter().any(|l| l.contains("NLSH_P2_READY")) {
                    seen_p2 = true;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(seen_p1 && seen_p2, "双面板 PTY 输出未就绪 (p1={seen_p1}, p2={seen_p2})");
    println!("  OK: 双 PTY 输出就绪, OSC 7 CWD 上报={seen_cwd}");

    println!("[3/5] 验证 5 大 Agent 遥测服务 (nlsh-telemetry)...");
    let rt = Runtime::new()?;
    let snap = rt.block_on(async {
        let tel = TelemetryService::spawn(nlsh_core::config::home_dir());
        tel.update_panes(vec![PaneProbeInput {
            id: PaneId(1),
            pid: p1.child_pid,
            cwd: cwd.to_string_lossy().into_owned(),
            command_running: false,
            command_epoch: 0,
            last_exit_code: Some(0),
        }]);
        tel.trigger_refresh(false);
        tokio::time::sleep(Duration::from_millis(600)).await;
        tel.latest()
    });
    println!(
        "  OK: 遥测快照已采集 (面板={}, 检测到本地 Quota 渠道={})",
        snap.panes.len(),
        snap.quotas
            .keys()
            .map(|k| k.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );

    println!("[4/5] 验证分流器、BSP+Stack 布局、三态 SPAWN/SEQ 与推理引擎...");
    assert!(matches!(
        classify_input(r#"printf "%s" "修复""#, InputMode::Auto, &aliases),
        DispatchDecision::NativePass { .. }
    ));
    assert!(matches!(
        classify_input("codex fix auth bug", InputMode::Auto, &aliases),
        DispatchDecision::NlRoute { .. }
    ));
    assert_eq!(
        build_agent_launch_cmd(
            AgentKind::Agy,
            Some(SpawnMode::Interactive),
            Some("{{RAW}}"),
            "在右边开个 agy 帮我排查构建报错"
        ),
        "agy -i '排查构建报错'"
    );
    assert_eq!(
        build_agent_launch_cmd(
            AgentKind::Claude,
            Some(SpawnMode::Interactive),
            Some("{{RAW}}"),
            "先把当前面板放大，再直接用 claude 帮我排查登录报错"
        ),
        "claude '排查登录报错'"
    );
    assert!(matches!(
        validate("sudo dd if=/dev/zero", &cwd, &[], &policy, &aliases),
        Verdict::Block(_)
    ));

    let cur_intent = ModelIntent::parse(
        r#"{"act":"SPAWN","layout":"current","agent":"claude"}"#,
    )?;
    assert!(matches!(
        cur_intent,
        ModelIntent::Spawn {
            layout: SpawnLayout::Current,
            ..
        }
    ));
    let seq_intent = ModelIntent::parse(
        r#"{"act":"SEQ","steps":[{"act":"UI","pane":"p1","op":"dock","region":"left"},{"act":"SPAWN","layout":"split","dir":"right","agent":"codex"}]}"#,
    )?;
    assert!(matches!(seq_intent, ModelIntent::Seq { ref steps } if steps.len() == 2));

    let mut tree = LayoutTree::new();
    let keep_p1 = tree.apply_spawn(SpawnLayout::Current, None, None, None);
    assert_eq!(keep_p1, PaneId(1));
    assert_eq!(tree.pane_count(), 1);
    let new_p = tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None);
    assert_eq!(new_p, PaneId(2));
    tree.apply_ui(new_p, UiOp::Zoom, None, None, None, None)?;
    tree.apply_ui(new_p, UiOp::Unzoom, None, None, None, None)?;

    let mut reg = PaneRegistry::new();
    reg.insert(PaneRecord::new(PaneId(1), cwd.to_string_lossy().into_owned()));
    let rects = tree.all_rects();
    let env = EnvSnapshot {
        cwd: cwd.to_string_lossy().into_owned(),
        files: vec!["Cargo.toml".into(), "docs".into()],
        ..Default::default()
    };
    let env_prefix = build_env_prefix(&reg.format_panes_prompt(PaneId(1), &rects), &env);

    let brain = if cfg.model_path.is_some() && cfg.inference_port.is_none() {
        BrainHandle::spawn(Box::new(nlsh_brain::LocalDualEngine::load_panels(&cfg)?), false)
    } else {
        BrainHandle::from_config(&cfg)?
    };
    if let Some(path) = &cfg.model_path {
        println!("  本地模型路径：{}", path.display());
    }
    rt.block_on(async {
        let intent = brain.infer_once(env_prefix, env, vec![], "最大化当前面板".into(), None).await?;
        println!("  前台面板推理 {intent:?}");
        assert!(matches!(intent, ModelIntent::Ui {op: UiOp::Zoom,..}), "预期放大面板，实际 {intent:?}");
        Ok::<(), anyhow::Error>(())
    })?;
    brain.shutdown();

    println!("[5/5] 验证 cosmic-text 纯 Rust 系统字体加载与字形光栅化...");
    let appearance = ui::settings::Appearance::load(&ui::settings::path())?;
    let mut atlas = GlyphAtlas::new(appearance.size);
    atlas.set_families(&appearance.terminal_font, &appearance.interface_font);
    let (glyphs, w) = atlas.shape_line("nlsh-gui 指挥舱 Ready", 13.0, false, true, false, None);
    assert!(!glyphs.is_empty() && w > 20.0);
    println!("  OK: 字体族 mono='{}' sans='{}', 栅格化字形数={}", atlas.mono_family, atlas.sans_family, glyphs.len());

    p1.shutdown();
    p2.shutdown();
    println!("SMOKE_TEST_PASSED");
    Ok(())
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    /// 更新本机安装的 nlsh-gui，保留已有会话
    Update {
        /// 同时下载默认模型
        #[arg(long, group = "mode")]
        with_model: bool,
        /// 只下载或校验模型
        #[arg(long, group = "mode")]
        model_only: bool,
        /// 离线回滚至上次安装
        #[arg(long, group = "mode")]
        rollback: bool,
    },
}

fn update(mode: &str) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new("bash");
    cmd.args(["-c", include_str!("../../../scripts/install.sh"), "nlsh-gui update", mode]);
    // Resolve the installed binary itself, even when invoked through PATH or a symlink.
    let exe = std::env::current_exe()?;
    let installed = exe.ancestors().nth(3)
        .filter(|base| base.ends_with("opt/nlsh-gui"))
        .and_then(|base| base.ancestors().nth(2));
    if let Some(prefix) = installed {
        let default = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local"));
        if std::env::var_os("NLSH_PREFIX").is_none() && default.as_deref() != Some(prefix) {
            cmd.env("NLSH_PREFIX", prefix);
        }
    }
    Err(cmd.exec().into())
}

mod native;
fn main() -> Result<()> {
    native::manual::dispatch()?;
    let cli = Cli::parse();
    if let Some(Command::Update { with_model, model_only, rollback }) = cli.command {
        return update(if with_model { "--with-model" } else if model_only { "--model-only" }
            else if rollback { "--rollback" } else { "program" });
    }
    if let Some(mode)=cli.remote_service { return remote::execute(&mode,&cli.session); }
    if let Some(raw) = cli.agent {
        let value = session::agent(&cli.session, raw).unwrap_or_else(|e|
            serde_json::json!({"ok":false,"code":"transport","error":e.to_string()}));
        println!("{value}");
        if value["ok"] != true { std::process::exit(1); }
        return Ok(());
    }
    if cli.list_sessions { return session::list(); }
    use session::Action;
    let action = if cli.attach { Some(Action::Attach) }
        else if cli.detach { Some(Action::Detach) }
        else if cli.status { Some(Action::Status) }
        else if cli.quit { Some(Action::Quit) }
        else { None };
    let ephemeral = cli.no_persist || cli.auto_exit_ms.is_some() || cli.smoke_test || cli.render_preview.is_some();
    anyhow::ensure!(!ephemeral || action.is_none(), "独立运行与会话控制选项不能同时使用");
    if !ephemeral && !cli.session_host {
        return session::launch(&cli.session, action);
    }
    let listener = if cli.session_host { Some(session::bind(&cli.session)?) } else { None };
    // Discover user CLI directories before entering the window event loop.
    native::program::user_dirs();
    let model_override=cli.model.is_some() || cli.no_model || cli.inference_port.is_some() || cli.compat_v8;
    let cfg = AppConfig::load(&LoadOverrides {
        config: cli.config,
        model: cli.model,
        inference_port: cli.inference_port,
        no_model: cli.no_model,
        n_gpu_layers: cli.n_gpu_layers,
        ascii_icons: if cli.ascii_icons { Some(true) } else { None },
        compat_v8: if cli.compat_v8 { Some(true) } else { None },
        ..Default::default()
    })?;

    if !cli.smoke_test && cli.render_preview.is_none() { startup::configure(); }
    let log_dir = cfg
        .audit_log_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _ = std::fs::create_dir_all(&log_dir);
    let _log_guard = {
        let appender = tracing_appender::rolling::never(&log_dir, "nlsh-gui.log");
        let (nb, guard) = tracing_appender::non_blocking::NonBlockingBuilder::default()
            .buffered_lines_limit(2048)
            .finish(appender);
        let _ = tracing_subscriber::fmt()
            .with_writer(nb)
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .try_init();
        guard
    };

    let resume_project = cli.cwd.is_none();
    let cwd = cli
        .cwd
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    if let Some(out_dir) = cli.render_preview {
        return run_render_preview(&out_dir, cfg.ascii_icons);
    }

    if cli.smoke_test {
        return run_smoke_test(cfg, cwd);
    }

    ui::run_gui(ui::AppRuntimeArgs {
        cfg,
        cwd,
        auto_exit_ms: cli.auto_exit_ms,
    }, listener, cli.session, resume_project,model_override)
}

fn run_render_preview(out_dir: &Path, ascii_icons: bool) -> Result<()> {
    if let Ok(theme_id) = std::env::var("NLSH_PREVIEW_THEME") {
        theme::set_active(&theme_id);
    }
    if let Ok(lang) = std::env::var("NLSH_PREVIEW_LANG") {
        ui::i18n::set_language(&lang);
    }
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let repo_root_str = repo_root.to_string_lossy().into_owned();

    let mut layout = LayoutTree::new();
    let p2 = layout.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, Some(PaneId(1)));
    let p3 = layout.apply_spawn(SpawnLayout::Split, Some(Dir::Down), None, Some(p2));
    let p4 = layout.apply_spawn(SpawnLayout::Stack, None, None, Some(p2));
    let _ = layout.apply_ui(p2, UiOp::Focus, None, None, None, None);

    let now_ms = now_unix_ms();
    let now_sec = (now_ms / 1000) as i64;
    let mut registry = PaneRegistry::new();

    let mut r1 = PaneRecord::new(PaneId(1), repo_root_str.clone());
    r1.agent = AgentKind::Shell;
    r1.activity = AgentActivity::Idle;
    r1.session_title = Some("构建并跑通全量单测".into());
    r1.last_active_ms = now_ms.saturating_sub(15_000);
    registry.insert(r1);

    let mut r2 = PaneRecord::new(p2, repo_root_str.clone());
    r2.agent = AgentKind::Claude;
    r2.model_name = "sonnet-4".into();
    r2.activity = AgentActivity::Thinking;
    r2.session_title = Some("排查登录鉴权报错".into());
    r2.context = ContextUsage {
        used_tokens: 84_200,
        max_tokens: 200_000,
        percent: Some(42),
        input_tokens: 2_100,
        output_tokens: 3_700,
        cache_read_tokens: 78_400,
        cache_write_tokens: 0,
        cost_usd: Some(0.142),
    };
    r2.last_active_ms = now_ms;
    registry.insert(r2);

    let mut r3 = PaneRecord::new(p3, repo_root_str.clone());
    r3.agent = AgentKind::Codex;
    r3.model_name = "gpt-5.4".into();
    r3.activity = AgentActivity::Idle;
    r3.session_title = Some("补全布局树单测".into());
    r3.context = ContextUsage {
        used_tokens: 136_000,
        max_tokens: 200_000,
        percent: Some(68),
        input_tokens: 4_000,
        output_tokens: 4_000,
        cache_read_tokens: 128_000,
        cache_write_tokens: 0,
        cost_usd: Some(0.089),
    };
    r3.last_active_ms = now_ms.saturating_sub(42_000);
    registry.insert(r3);

    let mut r4 = PaneRecord::new(p4, repo_root_str.clone());
    r4.agent = AgentKind::Pi;
    r4.model_name = "gemini-2.5".into();
    r4.activity = AgentActivity::Idle;
    r4.session_title = Some("脚本性能优化".into());
    r4.context = ContextUsage {
        used_tokens: 38_000,
        max_tokens: 200_000,
        percent: Some(19),
        input_tokens: 1_200,
        output_tokens: 900,
        cache_read_tokens: 35_900,
        cache_write_tokens: 0,
        cost_usd: Some(0.021),
    };
    r4.last_active_ms = now_ms.saturating_sub(120_000);
    registry.insert(r4);

    let mut telemetry = TelemetrySnapshot {
        updated_ms: now_ms as i64,
        ..Default::default()
    };
    telemetry.quotas.insert(
        AgentKind::Claude,
        QuotaInfo {
            provider: AgentKind::Claude,
            plan: "Max".into(),
            windows: vec![
                QuotaWindow {
                    label: "5h".into(),
                    used_percent: 45,
                    window_minutes: 300,
                    resets_at_unix_sec: now_sec + 6120,
                },
                QuotaWindow {
                    label: "7d".into(),
                    used_percent: 28,
                    window_minutes: 10080,
                    resets_at_unix_sec: now_sec + 180_000,
                },
            ],
            summary: String::new(),
            updated_unix_ms: now_sec * 1000,
            stale: false,
        },
    );
    telemetry.quotas.insert(
        AgentKind::Codex,
        QuotaInfo {
            provider: AgentKind::Codex,
            plan: "Plus".into(),
            windows: vec![
                QuotaWindow {
                    label: "5h".into(),
                    used_percent: 22,
                    window_minutes: 300,
                    resets_at_unix_sec: now_sec + 11_400,
                },
                QuotaWindow {
                    label: "7d".into(),
                    used_percent: 41,
                    window_minutes: 10080,
                    resets_at_unix_sec: now_sec + 250_000,
                },
            ],
            summary: "Credits: Unlimited".into(),
            updated_unix_ms: now_sec * 1000,
            stale: false,
        },
    );
    telemetry.quotas.insert(
        AgentKind::Agy,
        QuotaInfo {
            provider: AgentKind::Agy,
            plan: "Pro".into(),
            windows: vec![
                QuotaWindow {
                    label: "Gemini 5h".into(),
                    used_percent: 18,
                    window_minutes: 300,
                    resets_at_unix_sec: now_sec + 7500,
                },
                QuotaWindow {
                    label: "Claude 5h".into(),
                    used_percent: 61,
                    window_minutes: 300,
                    resets_at_unix_sec: now_sec + 2400,
                },
            ],
            summary: String::new(),
            updated_unix_ms: now_sec * 1000,
            stale: false,
        },
    );
    telemetry.quotas.insert(
        AgentKind::Pi,
        QuotaInfo {
            provider: AgentKind::Pi,
            plan: "OMP".into(),
            windows: vec![QuotaWindow {
                label: "5h".into(),
                used_percent: 14,
                window_minutes: 300,
                resets_at_unix_sec: now_sec + 4200,
            }],
            summary: "$1.24 today".into(),
            updated_unix_ms: now_sec * 1000,
            stale: false,
        },
    );
    telemetry.quotas.insert(
        AgentKind::OpenCode,
        QuotaInfo {
            provider: AgentKind::OpenCode,
            plan: "Go".into(),
            windows: vec![
                QuotaWindow {
                    label: "30d".into(),
                    used_percent: 12,
                    window_minutes: 43200,
                    resets_at_unix_sec: now_sec + 1_200_000,
                },
                QuotaWindow {
                    label: "5h".into(),
                    used_percent: 4,
                    window_minutes: 300,
                    resets_at_unix_sec: now_sec + 9000,
                },
            ],
            summary: String::new(),
            updated_unix_ms: now_sec * 1000,
            stale: false,
        },
    );

    let mut atlas = GlyphAtlas::new(13.5);
    atlas.set_scale_factor(1.5);

    let mut ui = UiState {
        width: 1360.0,
        height: 840.0,
        scale_factor: 1.5,
        focus_target: FocusTarget::CommandDock,
        input_mode: InputMode::Auto,
        live_route_hint: Some(LiveRouteHint::Spawn),
        dock_text: "先把 p3 放到左下角，再在右边开个 agy 帮我排查日志".into(),
        recalled_tools: vec!["agent_agy".into(), "rg_ops".into()],
        selection: Some(PaneSelection {
            pane: p3,
            start: (3, 2),
            end: (4, 34),
        }),
        ascii_icons,
        ..Default::default()
    };
    ui.dock_cursor_byte = ui.dock_text.len();
    ui.sidebar_expanded = true;
    ui.shell_sidebar = ui::sidebar::collect_shell_sidebar_data(&repo_root);

    // 第一遍获取各面板精确行列尺寸
    let mut vts: HashMap<PaneId, AlacrittyVtBackend> = HashMap::new();
    let probe_out = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &telemetry, &ui, now_ms);
    for (pid, cols, rows) in probe_out.pane_grid_sizes {
        let mut vt = AlacrittyVtBackend::new(cols, rows);
        if pid == PaneId(1) {
            vt.feed(
                b"\x1b[32mr@fedora\x1b[0m \x1b[34m~/nlsh-gui\x1b[0m $ cargo test --workspace\r\n\
                \x1b[32m   Compiling\x1b[0m nlsh-core, nlsh-layout, nlsh-policy, nlsh-brain, nlsh-app\r\n\
                \x1b[32m    Finished\x1b[0m `test` profile in 4.53s\r\n\
                \x1b[32mtest result: ok.\x1b[0m 43 passed; 0 failed; 0 ignored\r\n\r\n\
                \x1b[32mr@fedora\x1b[0m \x1b[34m~/nlsh-gui\x1b[0m $ ./target/release/nlsh-gui --smoke-test\r\n\
                \x1b[36m[1/5]\x1b[0m tools.d: 13 entries, aliases: 12 entries\r\n\
                \x1b[36m[2/5]\x1b[0m Dual PTY + OSC 7 CWD ready\r\n\
                \x1b[36m[3/5]\x1b[0m Telemetry 5 providers online (codex local)\r\n\
                \x1b[32mSMOKE_TEST_PASSED\x1b[0m\r\n\
                \x1b[32mr@fedora\x1b[0m \x1b[34m~/nlsh-gui\x1b[0m $ git diff --stat\r\n\
                \x1b[90m(clean - zero tracked modifications)\x1b[0m\r\n\
                \x1b[32mr@fedora\x1b[0m \x1b[34m~/nlsh-gui\x1b[0m $ ",
            );
        } else if pid == p2 {
            vt.feed(
                b"\x1b[38;2;217;119;87m\xe2\x97\x86 Claude Code\x1b[0m \x1b[90m(sonnet-4 \xc2\xb7 ~/nlsh-gui)\x1b[0m\r\n\r\n\
                \x1b[1m> \xe6\x8e\x92\xe6\x9f\xa5 crates/nlsh-policy/src/guard.rs \xe7\x9a\x84\xe9\x87\x8d\xe5\xae\x9a\xe5\x90\x91\xe6\xa3\x80\xe6\x9f\xa5\x1b[0m\r\n\r\n\
                \x1b[36m\xe2\x8f\xba Read\x1b[0m crates/nlsh-policy/src/guard.rs (lines 280-360)\r\n\
                \x1b[33m  Found 2 edge cases\x1b[0m in tee / append redirect validation:\r\n\
                  1. Quoted path containing spaces wasn't unescaped before prefix check\r\n\
                  2. Process substitution >(/bin/sh) now elevated to blacklist\r\n\r\n\
                \x1b[35m  Thinking...\x1b[0m Patching guard rules & adding 2 regression tests",
            );
        } else if pid == p3 {
            vt.feed(
                b"\x1b[38;2;16;163;127m\xe2\x97\x88 OpenAI Codex\x1b[0m \x1b[90m(gpt-5.4 \xc2\xb7 reasoning medium)\x1b[0m\r\n\r\n\
                \x1b[32m\xe2\x9c\x93\x1b[0m Added `spawn_current_keeps_layout_zoom_and_switches_stack_tab`\r\n\
                \x1b[32m\xe2\x9c\x93\x1b[0m Verified BSP Swap & Dock normalization in nlsh-layout\r\n\
                \x1b[90m  Running cargo test -p nlsh-layout -> 7 passed; 0 failed\x1b[0m\r\n\r\n\
                \xe2\x80\xba ",
            );
        }
        vts.insert(pid, vt);
    }

    let mut grids = HashMap::new();
    for (pid, vt) in &vts {
        grids.insert(*pid, vt.snapshot());
    }

    let clear = theme::rgba_hex(theme::BG_L0, 1.0);
    let clear_rgb = [clear[0] as f64, clear[1] as f64, clear[2] as f64];

    // 图 1: 主指挥舱 (聚焦 p2 Claude + 展开 Agent 额度侧边栏 + 聚焦边缘高亮)
    let out1 = render_cockpit(&mut atlas, &layout, &registry, &grids, &telemetry, &ui, now_ms);
    let (w1, h1, rgba1) =
        render_offscreen_rgba(1360, 840, 1.5, &mut atlas, &out1.draw_list, clear_rgb)?;
    let p1_path = out_dir.join("cockpit-main.png");
    save_rgba_png(&p1_path, w1, h1, &rgba1)?;
    println!("Saved preview 1 ({w1}x{h1}) -> {}", p1_path.display());

    let mut zoom = layout.clone();
    zoom.apply_ui(p2, UiOp::Zoom, None, None, None, None)?;
    let zoom_ui = UiState { focus_target: FocusTarget::PaneTerminal(p2), ..ui.clone() };
    let out = render_cockpit(&mut atlas, &zoom, &registry, &grids, &telemetry, &zoom_ui, now_ms);
    let (w, h, rgba) = render_offscreen_rgba(1360, 840, 1.5, &mut atlas, &out.draw_list, clear_rgb)?;
    save_rgba_png(&out_dir.join("cockpit-zoom.png"), w, h, &rgba)?;

    // 图 2: Shell 侧边栏 (聚焦 p1 Shell + 展开目录/磁盘空间侧边栏 + p1 边缘高亮)
    let mut shell_layout = layout.clone();
    let _ = shell_layout.apply_ui(PaneId(1), UiOp::Focus, None, None, None, None);
    let mut shell_ui = ui.clone();
    shell_ui.focus_target = FocusTarget::PaneTerminal(PaneId(1));
    let out_shell = render_cockpit(&mut atlas, &shell_layout, &registry, &grids, &telemetry, &shell_ui, now_ms);
    let (ws, hs, rgbas) =
        render_offscreen_rgba(1360, 840, 1.5, &mut atlas, &out_shell.draw_list, clear_rgb)?;
    let shell_path = out_dir.join("cockpit-shell-sidebar.png");
    save_rgba_png(&shell_path, ws, hs, &rgbas)?;
    println!("Saved preview shell ({ws}x{hs}) -> {}", shell_path.display());

    // 图 3: Squashed 折叠侧边栏 + Agent 菜单 + 内联保护条（无额度大弹窗）
    ui.sidebar_expanded = false;
    ui.agent_menu_open = true;
    ui.agent_placement = AgentLaunchPlacement::Auto;
    ui.inline_banner = Some(InlineBanner::BusyPaneWarning {
        pane: p2,
        running_proc: "claude".into(),
        cmd: "cargo test".into(),
        fallback_agent: AgentKind::Shell,
        fallback_cwd: repo_root,
    });
    let out2 = render_cockpit(&mut atlas, &layout, &registry, &grids, &telemetry, &ui, now_ms);
    let (w2, h2, rgba2) =
        render_offscreen_rgba(1360, 840, 1.5, &mut atlas, &out2.draw_list, clear_rgb)?;
    let p2_path = out_dir.join("cockpit-overlays.png");
    save_rgba_png(&p2_path, w2, h2, &rgba2)?;
    println!("Saved preview 2 ({w2}x{h2}) -> {}", p2_path.display());

    Ok(())
}
