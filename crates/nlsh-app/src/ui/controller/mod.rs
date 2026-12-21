mod agents;
mod workspace;
mod commands;
mod input;
mod palette;
mod remote;
mod events;
mod floating;
mod window;
mod updates;
use runner::config as run_config;
pub(super) mod runner;
pub(super) mod shortcuts;
use shortcuts::Surface;
use agents::{fork, handoff, launcher};
use workspace::{projects, session_memory};
use commands::{feedback, referent};
#[cfg(test)]
pub(crate) use projects::valid_scoped_input;
use crate::session::Action;
use super::{settings, notices, reorder::Reorder, sidebar::{git, file_ops}};
use crate::render::theme::{
    TOP_BAR_H, PANE_GAP, PANE_HEADER_H, SIDEBAR_EXPANDED_W, SIDEBAR_SQUASHED_W,
};
use crate::render::{GlyphAtlas, WgpuRenderer};
use crate::terminal::{encode_winit_key, AlacrittyVtBackend, OscEvent, PanePty, PtyMsg, VtBackend};
use crate::ui::cockpit::{
    compute_workspace_rect, render_cockpit, AgentLaunchPlacement, HitRegion, HitTarget,
    InlineBanner, LiveRouteHint, PaneSelection, UiState,
};
use crate::ui::sidebar::{ShellSidebarData, collect_tree, estimate_single_agent_quota_h};
use anyhow::Result;
use nlsh_brain::{build_env_prefix, BrainHandle, SummaryOutcome};
use nlsh_core::{
    clean_cmd, AgentActivity, AgentKind, AppConfig, Axis, Dir, DispatchOutcome, EnvSnapshot,
    FocusTarget, InputMode, ModelIntent, PaneId, SpawnLayout, UiOp,
};
use nlsh_layout::registry::now_unix_ms;
use nlsh_layout::{LayoutTree, PaneRecord, PaneRegistry};
use nlsh_policy::{
    build_agent_launch_cmd, classify_input, load_shell_aliases, shell_quote,
    validate, write_audit, AuditEntry, DispatchDecision, Policy, Verdict,
};
use nlsh_telemetry::{PaneProbeInput, TelemetryService, TelemetrySnapshot};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

#[derive(Debug, Clone)]
pub enum UserEvent {
    Notice(PaneId),
    Agent(Vec<u8>, Instant, mpsc::Sender<String>),
    Session(Action, mpsc::Sender<String>),
    Wake,
    Quit,
}

pub struct AppRuntimeArgs {
    pub cfg: AppConfig,
    pub cwd: PathBuf,
    pub auto_exit_ms: Option<u64>,
}

struct PaneRuntime {
    pty: PanePty,
    vt: AlacrittyVtBackend,
}

enum AsyncResult {
    Sessions(uuid::Uuid,Result<Vec<String>>),
    Hosts(uuid::Uuid,Vec<String>),
    Index(uuid::Uuid,Vec<PathBuf>),
    Topic(referent::Search),
    ModelLoaded(u64,bool),
    OpenError(String),
    FilePreview(uuid::Uuid,Result<Vec<file_ops::Item>>),
    FileDone(uuid::Uuid,Result<usize>),
    Sidebar(ShellSidebarData, run_config::Catalog),
    Diff(git::Target, Vec<String>),
    Stage(Result<(), String>),
    BrainInfer {
        raw_input: String,
        submitted: LayoutTree,
        res: Result<ModelIntent>,
    },
    L2Summary {
        sample: Option<(AgentKind, Vec<String>)>,
        output_at: u64,
        res: Result<(PaneId, SummaryOutcome)>,
    },
}

struct DragState {
    before: LayoutTree,
    path: Vec<bool>,
    axis: Axis,
    split_rect: [f32; 4],
}

pub struct CockpitApp {
    remote:Option<crate::remote::client::SessionClient>,
    rt: Option<Runtime>,
    cfg: AppConfig,
    policy: Policy,
    aliases: HashSet<String>,
    cwd: PathBuf,
    layout: LayoutTree,
    registry: PaneRegistry,
    panes: HashMap<PaneId, PaneRuntime>,
    run_terms: HashMap<PaneId, PaneRuntime>,
    retiring: tokio::task::JoinSet<()>,
    pty_tx: mpsc::SyncSender<PtyMsg>,
    pty_rx: mpsc::Receiver<PtyMsg>,
    telemetry: TelemetryService,
    telemetry_snap: TelemetrySnapshot,
    brain: BrainHandle,
    feedback: feedback::Feedback,
    appearance: settings::Appearance,
    model_failed: bool,
    model_base: AppConfig,
    model_override: bool,
    model_generation:u64,
    start_model: Option<mpsc::Sender<()>>,
    launches: launcher::LaunchHistory,
    pi_extension: Option<fork::PiExtension>,
    async_tx: mpsc::Sender<AsyncResult>,
    async_rx: mpsc::Receiver<AsyncResult>,
    proxy: EventLoopProxy<UserEvent>,
    wake_cb: Arc<dyn Fn() + Send + Sync>,
    dock_queue: VecDeque<(String, InputMode)>,
    discard_inference: bool,
    dock_history: Vec<String>,
    dock_history_idx: Option<usize>,
    dock_draft: String,
    ui: UiState,
    projects: projects::Projects,
    session_name: Option<String>,
    started: bool,
    memory: session_memory::Memory,
    quit_armed: Option<Instant>,
    renderer: Option<WgpuRenderer>,
    window: Option<Arc<Window>>,
    atlas: GlyphAtlas,
    hits: Vec<HitRegion>,
    grids: HashMap<PaneId, crate::terminal::RenderGrid>,
    last_pane_sizes: Vec<(PaneId, u16, u16)>,
    pane_body_rects: Vec<(PaneId, [f32; 4], f32, f32)>,
    selecting_pane: Option<PaneId>,
    last_cursor: CursorIcon,
    mods: ModifiersState,
    ime_target: Option<(Surface, FocusTarget)>,
    float_drag:Option<floating::Gesture>,
    drag: Option<DragState>,
    reorder: Option<Reorder>,
    last_probe: Instant,
    sidebar_pending: bool,
    diff_pending: bool,
    diff_dirty: bool,
    stage_refresh: bool,
    stage_pending: bool,
    last_summary_check: Instant,
    last_sidebar_cwd: String,
    last_sidebar_refresh: Instant,
    last_cwd_override_ms: HashMap<PaneId, u64>,
    title_click:Option<(Instant,(f32,f32))>,
    last_anim_tick: Instant,
    start_time: Instant,
    auto_exit_ms: Option<u64>,
}

impl CockpitApp {
    #[cfg(test)]
    fn new(args: AppRuntimeArgs, proxy: EventLoopProxy<UserEvent>) -> Result<Self> {
        Self::configured(args,proxy,true)
    }
    fn configured(mut args: AppRuntimeArgs, proxy: EventLoopProxy<UserEvent>, model_override:bool) -> Result<Self> {
        let rt = Runtime::new()?;
        let policy = Policy::load(&args.cfg.policy_path);
        let aliases = load_shell_aliases();

        let (pty_tx, pty_rx) = mpsc::sync_channel::<PtyMsg>(256);
        let (async_tx, async_rx) = mpsc::channel::<AsyncResult>();
        let proxy_wake = proxy.clone();
        let wake_cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = proxy_wake.send_event(UserEvent::Wake);
        });

        let telemetry = {
            let _g = rt.enter();
            TelemetryService::spawn(nlsh_core::config::home_dir())
        };

        let appearance = settings::Appearance::load(&settings::path()).unwrap_or_else(|err| {
            tracing::warn!("无法读取外观配置 {err}");
            settings::Appearance::default()
        });
        let model_base=args.cfg.clone();
        if !model_override {args.cfg=appearance.model_config(&model_base);}
        let loading = args.cfg.model_path.is_some();
        let (start_model, first_frame) = mpsc::channel();
        let brain = if loading {
            Self::load_local(args.cfg.clone(),async_tx.clone(),wake_cb.clone(),0,Some(first_frame),None)
        } else {BrainHandle::from_config(&args.cfg)?};

        let mut layout = LayoutTree::new();
        let mut registry = PaneRegistry::new();
        let mut panes = HashMap::new();

        let p1 = PaneId(1);
        let pty = PanePty::spawn(
            p1,
            &args.cfg.shell,
            &args.cwd,
            100,
            30,
            pty_tx.clone(),
            Some(Arc::clone(&wake_cb)),
        )?;
        pty.watch_exit(&rt, pty_tx.clone(), wake_cb.clone());
        let mut rec = PaneRecord::new(p1, args.cwd.to_string_lossy().into_owned());
        rec.pid = pty.child_pid;
        rec.ls_preview = read_dir_preview(&args.cwd);
        rec.l1_title = "Shell 终端".into();
        registry.insert(rec);
        panes.insert(
            p1,
            PaneRuntime {
                pty,
                vt: AlacrittyVtBackend::new(100, 30),
            },
        );
        layout.focused = p1;

        let mut ui = UiState::default();
        ui.ascii_icons = args.cfg.ascii_icons;
        ui.model_loading = loading;
        ui.model_available=loading || args.cfg.inference_port.is_some();

        ui.sidebar_quota_progress = 0.0;
        let mut atlas = GlyphAtlas::new(appearance.size);
        appearance.apply(&mut atlas, &mut ui);
        ui.sync_sidebar_width();
        let mut app = Self {
            remote:None,
            rt: Some(rt),
            cfg: args.cfg,
            model_failed: false,
            model_base,model_override,model_generation:0,
            start_model: loading.then_some(start_model),
            launches: Default::default(),
            pi_extension: None,
            policy,
            aliases,
            cwd: args.cwd,
            layout,
            registry,
            panes,
            run_terms: HashMap::new(),
            retiring: tokio::task::JoinSet::new(),
            pty_tx,
            pty_rx,
            telemetry,
            telemetry_snap: TelemetrySnapshot::default(),
            brain,
            async_tx,
            async_rx,
            proxy,
            wake_cb,
            dock_queue: VecDeque::new(),
            discard_inference: false,
            dock_history: Vec::new(),
            dock_history_idx: None,
            dock_draft: String::new(),
            ui,
            window: None,
            projects: Default::default(),
            session_name: None,
            started: false,
            memory: Default::default(),
            quit_armed: None,
            renderer: None,
            atlas,
            feedback: feedback::Feedback::default(),
            appearance,
            hits: Vec::new(),
            grids: HashMap::new(),
            last_pane_sizes: Vec::new(),
            pane_body_rects: Vec::new(),
            selecting_pane: None,
            last_cursor: CursorIcon::Default,
            mods: ModifiersState::empty(),
            ime_target: None,
            float_drag:None,
            drag: None,
            reorder: None,
            last_probe: Instant::now() - Duration::from_secs(1),
            sidebar_pending: false,
            diff_pending: false,
            diff_dirty: false,
            stage_refresh: false,
            stage_pending: false,
            last_summary_check: Instant::now(),
            last_sidebar_cwd: String::new(),
            last_sidebar_refresh: Instant::now() - Duration::from_secs(10),
            last_cwd_override_ms: HashMap::new(),
            title_click:None,
            last_anim_tick: Instant::now(),
            start_time: Instant::now(),
            auto_exit_ms: args.auto_exit_ms,
        };
        app.refresh_sidebar_if_needed(true);
        Ok(app)
    }

    fn show_toast(&mut self, msg: &str, accent: u32) {
        self.ui.toast = Some((msg.to_owned(), accent, now_unix_ms() + 3000));
    }
}

fn looks_like_spawn_hint(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    let has_agent = ["claude", "codex", "agy", "opencode", "pi", "克劳德", "扣德克斯", "阿吉", "开放代码"]
        .iter()
        .any(|a| low.contains(a));
    let has_launch = ["启动", "开个", "开一个", "打开", "新建", "分屏", "堆叠", "新面板", "新窗口"]
        .iter()
        .any(|v| low.contains(v));
    has_agent || has_launch
}

fn clipboard_copy(text: String) {
    std::thread::spawn(move || {
        for (bin, args) in [
            ("wl-copy", &["--type", "text/plain;charset=utf-8"][..]),
            ("xsel", &["--clipboard", "--input"][..]),
        ] {
            if bin == "wl-copy" && std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("WAYLAND_SOCKET").is_none() { continue; }
            if let Ok(mut child) = Command::new(bin)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                if child.wait().is_ok_and(|status| status.success()) { return; }
            }
        }
    });
}

fn clipboard_paste() -> Option<String> {
    for (bin, args) in [
        ("wl-paste", &["--no-newline"][..]),
        ("xsel", &["--clipboard", "--output"][..]),
    ] {
        if let Ok(out) = Command::new(bin).args(args).output() {
            if out.status.success() {
                return Some(String::from_utf8_lossy(&out.stdout).into_owned());
            }
        }
    }
    None
}

fn read_dir_preview(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten().take(40) {
            out.push(e.file_name().to_string_lossy().into_owned());
        }
    }
    out.sort();
    out.truncate(30);
    out
}

pub fn run_gui(args: AppRuntimeArgs, listener: Option<std::os::unix::net::UnixListener>, name: String, resume_project: bool, model_override:bool) -> Result<()> {
    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let mut app = CockpitApp::configured(args, proxy.clone(),model_override)?;
    if let Some(listener) = listener {
        app.load_session(&name, resume_project);
        app.session_name = Some(name);
        crate::session::listen(listener, proxy)?;
    }
    event_loop.run_app(&mut app)?;
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod queue_test;
