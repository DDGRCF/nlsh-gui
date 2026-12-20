#[path="run_config.rs"]
mod run_config;
#[path="runner.rs"]
pub(super) mod runner;
#[path="shortcuts.rs"]
pub(super) mod shortcuts;
use shortcuts::Surface;
#[path="feedback.rs"]
mod feedback;
#[path="launcher.rs"]
mod launcher;
#[path="session_memory.rs"]
mod session_memory;
#[path="projects.rs"]
mod projects;
#[cfg(test)]
pub(crate) use projects::valid_scoped_input;
#[path="fork.rs"]
mod fork;
#[path="handoff.rs"]
mod handoff;
#[path="referent.rs"]
mod referent;
#[path="agent.rs"]
mod agent;
use crate::session::Action;
use super::{settings, git, notices, file_ops, reorder::Reorder};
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
    rt: Option<Runtime>,
    cfg: AppConfig,
    policy: Policy,
    aliases: HashSet<String>,
    cwd: PathBuf,
    layout: LayoutTree,
    registry: PaneRegistry,
    panes: HashMap<PaneId, PaneRuntime>,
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

#[path="model_settings.rs"]
mod model_settings;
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
        rec.l1_title = "常驻 Bash 终端".into();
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

    fn sidebar_cwd(&self) -> String {
        self.ui.explorer.directory.clone()
            .or_else(|| self.registry.get(self.layout.focused).map(|r| r.cwd.clone()))
            .unwrap_or_else(|| self.cwd.to_string_lossy().into_owned())
    }

    fn refresh_sidebar_if_needed(&mut self, force: bool) {
        let cwd = self.sidebar_cwd();
        let cwd_changed = cwd != self.last_sidebar_cwd;
        if self.sidebar_pending || (!force && !cwd_changed
            && self.last_sidebar_refresh.elapsed() < Duration::from_secs(3)) {
            return;
        }
        let Some(rt) = &self.rt else { return };
        let loaded = if cwd_changed { 0 } else { self.ui.shell_sidebar.loaded_count };
        let explorer = &self.ui.explorer;
        let expanded=if cwd_changed {HashSet::new()}else{explorer.expanded.clone()};
        let tx = self.async_tx.clone();
        let wake = self.wake_cb.clone();
        self.sidebar_pending = true;
        self.stage_refresh = false;
        self.last_sidebar_refresh = Instant::now();
        rt.spawn_blocking(move || {
            let mut data = collect_tree(Path::new(&cwd),expanded);
            data.preserve_loaded_count(loaded);
            let runs = run_config::Catalog::discover(Path::new(&cwd));
            let _ = tx.send(AsyncResult::Sidebar(data, runs));
            wake();
        });
    }

    fn apply_sidebar(&mut self, next_data: ShellSidebarData) {
        self.sidebar_pending = false;
        if !self.stage_pending && !self.stage_refresh {
            self.ui.git_busy = false;
        }
        let cwd = next_data.cwd.clone();
        if self.sidebar_cwd() != cwd {
            self.last_sidebar_refresh = Instant::now() - Duration::from_secs(3);
            return;
        }
        let cwd_changed = cwd != self.last_sidebar_cwd;
        if cwd_changed {
            self.ui.explorer.expanded.clear();
            self.ui.explorer.marked.clear();
        } else if self.ui.explorer.expanded!=next_data.expanded {
            self.refresh_sidebar_if_needed(true);
            return;
        }
        if let Some(p) = &mut self.ui.git_picker {
            let old = p.target(self.ui.shell_sidebar.git.as_ref());
            let idx = p.selected;
            p.filter(next_data.git.as_ref());
            if let (Some((root, row)), Some(g)) = (old, &next_data.git) {
                if root == g.root {
                    p.selected = p.indices.iter().position(|&i| g.rows[i] == row)
                        .or_else(|| p.indices.iter().position(|&i| g.rows[i].path == row.path))
                        .unwrap_or(idx.min(p.indices.len().saturating_sub(1)));
                }
            }
            if p.indices.is_empty() { p.full = false; }
            self.diff_dirty = true;
        }
        if cwd_changed {
            self.ui.sidebar_scroll = 0;
            self.ui.motion.sidebar_scroll_visual = 0.0;
            self.last_sidebar_cwd = cwd;
            if !self.ui.shell_sidebar.entries.is_empty() {
                let first_paths: Vec<_> = next_data.entries.iter().take(14)
                    .map(|e| e.full_path.clone()).collect();
                self.ui.motion.mark_dir_changed(&first_paths);
            }
        } else {
            let old=&self.ui.shell_sidebar;
            if self.ui.motion.enabled {
                let changed=old.expanded!=next_data.expanded;
                let positions:HashMap<_,_>=old.entries.iter().enumerate()
                    .map(|(i,e)|(&e.full_path,i)).collect();
                let cursor=self.ui.explorer.cursor;
                let end=next_data.loaded_count.max(cursor.saturating_add(48));
                for (i,e) in next_data.entries.iter().take(end).enumerate() {
                    match positions.get(&e.full_path) {
                        None => self.ui.motion.mark_dir_added(e.full_path.clone()),
                        Some(&j) if changed && i!=j && i.abs_diff(cursor)<48 =>
                            self.ui.motion.tree_shift(e.full_path.clone(),i>j),
                        _=>{}
                    }
                }
            }
            self.ui.sidebar_scroll = self.ui.sidebar_scroll.min(next_data.entries.len().saturating_sub(1));
        }
        self.ui.explorer.refresh(&next_data);
        self.ui.shell_sidebar = next_data;
    }

    fn is_sidebar_animating(&self) -> bool {
        let agent = self
            .registry
            .get(self.layout.focused)
            .map(|r| r.agent)
            .unwrap_or(AgentKind::Shell);
        let target_q = if agent.is_agent() { 1.0 } else { 0.0 };
        let target_w = if self.ui.sidebar_expanded && self.ui.width >= 640.0 {
            SIDEBAR_EXPANDED_W
        } else {
            SIDEBAR_SQUASHED_W
        };
        (target_q - self.ui.sidebar_quota_progress).abs() >= 0.004
            || (target_w - self.ui.sidebar_width_anim).abs() >= 0.5
    }

    fn is_any_animating(&self) -> bool {
        self.is_sidebar_animating() || self.ui.motion.is_active()
    }

    fn advance_ui_animations(&mut self) -> bool {
        let dt = self
            .last_anim_tick
            .elapsed()
            .as_secs_f32()
            .clamp(0.001, 0.033);
        self.last_anim_tick = Instant::now();

        let focused_rec = self.registry.get(self.layout.focused);
        let agent = focused_rec.map(|r| r.agent).unwrap_or(AgentKind::Shell);
        if agent.is_agent() {
            self.ui.sidebar_last_agent = Some(agent);
        }

        let target_q = if agent.is_agent() { 1.0 } else { 0.0 };
        let k_q = 1.0 - (-dt * 14.0).exp();
        if (target_q - self.ui.sidebar_quota_progress).abs() < 0.004 {
            self.ui.sidebar_quota_progress = target_q;
            if target_q == 0.0 {
                self.ui.sidebar_last_agent = None;
            }
        } else {
            self.ui.sidebar_quota_progress += (target_q - self.ui.sidebar_quota_progress) * k_q;
        }

        let target_w = if self.ui.sidebar_expanded && self.ui.width >= 640.0 {
            SIDEBAR_EXPANDED_W
        } else {
            SIDEBAR_SQUASHED_W
        };
        if self.ui.sidebar_width_anim <= 0.0 {
            self.ui.sidebar_width_anim = target_w;
        } else {
            let k_w = 1.0 - (-dt * 16.0).exp();
            if (target_w - self.ui.sidebar_width_anim).abs() < 0.5 {
                self.ui.sidebar_width_anim = target_w;
            } else {
                self.ui.sidebar_width_anim += (target_w - self.ui.sidebar_width_anim) * k_w;
            }
        }

        let win_w = self.ui.width.max(360.0);
        let win_h = self.ui.height.max(260.0);
        let effective_expanded = self.ui.sidebar_expanded && win_w >= 640.0;
        let quota_agent = if agent.is_agent() {
            Some(agent)
        } else if self.ui.sidebar_quota_progress > 0.01 {
            self.ui.sidebar_last_agent.filter(|a| a.is_agent())
        } else {
            None
        };
        let quota_windows: Vec<u8> = quota_agent
            .and_then(|ag| self.telemetry_snap.quotas.get(&ag))
            .map(|q| q.windows.iter().take(3).map(|w| w.used_percent).collect())
            .unwrap_or_default();
        let target_quota_h = quota_agent
            .map(|ag| estimate_single_agent_quota_h(ag, &self.telemetry_snap))
            .unwrap_or(0.0);
        let target_disk_pct = self
            .ui
            .shell_sidebar
            .current_disk
            .as_ref()
            .map(|d| d.used_percent);
        let visible_paths: Vec<PathBuf> = self
            .ui
            .shell_sidebar
            .entries
            .iter()
            .take(12)
            .map(|e| e.full_path.clone())
            .collect();
        let sb_active = self.ui.motion.step_sidebar(
            dt,
            effective_expanded,
            agent,
            &quota_windows,
            target_quota_h,
            target_disk_pct,
            self.ui.sidebar_scroll,
            &visible_paths,
        );

        let is_tui_sleep = matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_))
            && (self.ui.locked_panes.contains(&self.layout.focused) || focused_rec.is_some_and(|r| r.is_busy_interactive()));
        let dock_h = self.ui.dock_height(is_tui_sleep);
        let sidebar_w = if self.ui.sidebar_width_anim > 0.0 && win_w >= 640.0 {
            self.ui
                .sidebar_width_anim
                .clamp(SIDEBAR_SQUASHED_W, SIDEBAR_EXPANDED_W)
        } else {
            target_w
        };
        let ws = compute_workspace_rect(win_w, win_h, sidebar_w, dock_h);
        // Use the final sidebar width and ignore transient banners. Keep at least
        // 26 columns and six rows after the header, padding and pane gaps.
        let target = compute_workspace_rect(win_w, win_h, target_w, self.ui.dock_height(false));
        self.layout.set_min_tile(
            (26. * self.atlas.mono_cell_w + 28. + PANE_GAP).ceil() / target[2],
            (6. * self.atlas.mono_line_h + PANE_HEADER_H + 21. + PANE_GAP).ceil() / target[3],
        );
        if self.reorder.as_ref().is_some_and(|r| !r.valid(&self.layout)) {
            self.reorder = None;
        }
        self.ui.motion.lifted = self.reorder.as_mut().and_then(|r| r.update_drag(self.ui.hover_pos?, ws, self.mods.shift_key()));
        let preview = self.reorder.as_ref().and_then(Reorder::preview).unwrap_or(&self.layout);
        let snap = preview.snapshot();
        let ws_active = self.ui.motion.step_workspace(
            dt,
            self.ui.dragging_divider,
            preview,
            &snap,
            &self.registry,
            ws,
        );
        let menu_active = super::menu::Motion::tick(&mut self.ui, dt);
        self.ui.motion.set_active(sb_active || ws_active || menu_active);

        self.is_any_animating()
    }

    fn drain_pty_and_events(&mut self) -> bool {
        let mut dirty = false;
        let now = now_unix_ms();

        let mut notifications = Vec::new();
        let mut per_pane_bytes: HashMap<PaneId, usize> = HashMap::new();
        let mut check_exits = self.last_probe.elapsed() >= Duration::from_millis(500);
        while let Ok(msg) = self.pty_rx.try_recv() {
            if self.panes.get(&msg.pane_id).is_none_or(|rt| rt.pty.child_pid != msg.child_pid) {
                continue;
            }
            if msg.eof {
                if let Some(job) = self.ui.runs.jobs.get_mut(&msg.pane_id) { job.eof = true; }
                check_exits |= self.panes.contains_key(&msg.pane_id);
                continue;
            }
            if let Some(rt) = self.panes.get_mut(&msg.pane_id) {
                // Hidden PTYs still process every byte. Do not redraw unrelated panes
                // on every chunk of a background build.
                dirty |= self.grids.contains_key(&msg.pane_id) || !msg.osc_events.is_empty();
                let count = per_pane_bytes.entry(msg.pane_id).or_insert(0);
                *count += msg.bytes.len();
                rt.vt.feed(&msg.bytes);
                let mut focused_cmd_finished = false;
                if let Some(rec) = self.registry.get_mut(msg.pane_id) {
                    rec.last_output_ms = now;
                    rec.last_active_ms = now;
                    rec.is_alt_screen = rt.vt.is_alt_screen();
                    for ev in msg.osc_events {
                        match ev {
                            OscEvent::CwdChanged(new_cwd) => {
                                if rec.cwd != new_cwd {
                                    rec.cwd = new_cwd.clone();
                                    rec.ls_preview = read_dir_preview(Path::new(&new_cwd));
                                    self.last_cwd_override_ms.insert(msg.pane_id, now);
                                }
                            }
                            OscEvent::CmdStart => {
                                rec.command_epoch += 1;
                                rec.command_running = true;
                                if rec.last_exit_code.take().is_some_and(|c| c != 0) {
                                    rec.l2_title = None;
                                    rec.has_error = false;
                                }
                                rec.activity = AgentActivity::Running;
                            }
                            // Bash also runs PROMPT_COMMAND after empty input.
                            OscEvent::CmdFinished(_) if !rec.command_running => {}
                            OscEvent::CmdFinished(code) => {
                                if rec.agent.is_agent() {
                                    if let Some(c) = code.filter(|c| *c != 0) {
                                        notifications.push((msg.pane_id, rec.agent, notices::Kind::Exit(c)));
                                    }
                                    self.ui.notices.reset(msg.pane_id);
                                }
                                rec.command_epoch += 1;
                                rec.command_running = false;
                                rec.activity = if code.is_some_and(|c| c != 0) {
                                    AgentActivity::Error
                                } else {
                                    AgentActivity::Idle
                                };
                                rec.last_exit_code = code;
                                rec.cmd_count_since_summary += 1;
                                rec.has_error = code.is_some_and(|c| c != 0);
                                if let Some(c) = code.filter(|c| *c != 0) {
                                    rec.l2_title = Some(format!("退出码 {c}"));
                                } else if rec.l2_title.as_deref().is_some_and(|s| s.starts_with("退出码 ")) {
                                    rec.l2_title = None;
                                }
                                if msg.pane_id == self.layout.focused {
                                    focused_cmd_finished = true;
                                }
                            }
                            OscEvent::Title(t) => {
                                if !t.trim().is_empty() {
                                    rec.l1_title = t;
                                }
                            }
                            OscEvent::PromptStart => {
                                if rec.command_running {
                                    rec.command_epoch += 1;
                                    rec.command_running = false;
                                    rec.activity = AgentActivity::Idle;
                                }
                            }
                        }
                    }
                }
                if focused_cmd_finished {
                    self.last_sidebar_refresh = Instant::now() - Duration::from_secs(10);
                }
                if *count >= 64 * 1024 {
                    break;
                }
            }
        }

        // Check before applying asynchronous plans, so an exited target cannot be reused.
        if check_exits {
            let exited: Vec<_> = self.panes.iter().filter_map(|(&id, rt)| {
                if self.ui.runs.jobs.get(&id).is_some_and(|j| !j.eof || j.code.is_some()) { return None; }
                rt.pty.exit_code().map(|code| (id, code))
            }).collect();
            for (id, code) in exited {
                dirty = true;
                if self.finish_run(id, code) { continue; }
                if self.panes.len() == 1 {
                    if let Some(rec) = self.registry.get_mut(id) {
                        rec.activity = AgentActivity::Exited(code);
                        rec.command_running = false;
                    }
                    self.dock_queue.clear();
                    self.discard_inference = true;
                    return true;
                }
                if let Err(err) = self.retire_pane(id) {
                    tracing::warn!("回收面板 {id} 失败 {err}");
                    continue;
                }
                notifications.retain(|(pane, _, _)| *pane != id);
                if code != 0 {
                    self.show_toast(&format!("{id} 已退出，退出码 {code}"), 0xDB6D28);
                }
            }
        }

        while let Ok(res) = self.async_rx.try_recv() {
            dirty = true;
            match res {
                AsyncResult::ModelLoaded(generation,ok) => {
                    if generation!=self.model_generation{continue;}
                    self.ui.model_loading = false;
                    if !ok {
                        self.model_failed = true;
                        self.ui.model_available=false;
                        self.activate_terminal();
                        self.show_toast("模型加载失败，AI 不可用，请检查模型文件", 0xDB6D28);
                    }
                }
                AsyncResult::FilePreview(id,result) => {
                    if let Some(d)=self.ui.explorer.dialog.as_mut().filter(|d|d.id==id) {
                        match result {Ok(items)=>d.items=items,Err(err)=>d.message=format!("{err:#}")}
                    }
                }
                AsyncResult::FileDone(id,result) => {
                    if self.ui.explorer.dialog.as_ref().is_some_and(|d|d.id==id){
                        match result {
                            Ok(count)=>{
                                self.ui.explorer.dialog=None;
                                self.ui.explorer.marked.clear();
                                self.show_toast(&format!("已完成 {count} 项"),0x34D399);
                            }
                            Err(err)=>{
                                let d=self.ui.explorer.dialog.as_mut().unwrap();
                                d.busy=false;
                                d.message=format!("{err:#}");

                            }
                        }
                    }
                    self.last_sidebar_refresh=Instant::now()-Duration::from_secs(3);
                    self.refresh_sidebar_if_needed(true);
                }
                AsyncResult::OpenError(error) => self.show_toast(&error, 0xDB6D28),
                AsyncResult::Sidebar(data, catalog) => {
                    if data.cwd == self.sidebar_cwd() {
                        self.ui.runs.sync(data.cwd.clone(), catalog, &self.ui.projects.current);
                    }
                    self.apply_sidebar(data);
                }
                AsyncResult::Diff(target, lines) => {
                    self.diff_pending = false;
                    if let Some(p) = &mut self.ui.git_picker {
                        if p.preview.as_ref() == Some(&target) {
                            p.lines = lines;
                        }
                    }
                }
                AsyncResult::Topic(search) => self.finish_reference(search),
                AsyncResult::Stage(result) => {
                    if let Some(p) = &mut self.ui.git_picker { p.error = result.err(); }
                    self.stage_pending = false;
                    self.stage_refresh = true;
                    self.last_sidebar_refresh = Instant::now() - Duration::from_secs(4);
                }
                AsyncResult::BrainInfer {
                    raw_input,
                    submitted,
                    res,
                } => {
                    self.ui.inferring = false;
                    if let Ok(intent) = &res { self.feedback.prediction(intent); }
                    if std::mem::take(&mut self.discard_inference) {
                        self.dock_status("cancelled");
                        self.feedback_finish();
                        self.advance_dock_queue();
                        continue;
                    }
                    match res {
                        Ok(ModelIntent::Ignore) => {
                            self.dock_status("ignored");
                            self.dock_queue.clear();
                            self.show_toast("没有识别到明确的面板操作", 0x9BA4B5);
                        }
                        Ok(intent) => {
                            let target_pane_at_submit = submitted.focused;
                            if self.layout.hidden != submitted.hidden || self.layout.root != submitted.root
                                || self.layout.zoomed != submitted.zoomed
                                || self.layout.focused != target_pane_at_submit
                                || !self.panes.contains_key(&target_pane_at_submit)
                                || self.surface() != Surface::Workspace
                                || self.drag.is_some() || self.reorder.is_some()
                                || self.ui.inline_banner.is_some()
                            {
                                self.dock_queue.clear();
                                self.dock_status("stale");
                                self.show_toast("界面已改变，已取消本次及排队操作", 0xDB6D28);
                                self.feedback_finish();
                                continue;
                            }
                            if let ModelIntent::Handoff { pane, agent } = &intent {
                                self.dock_queue.clear();
                                if let Err(err)=self.model_handoff(&raw_input,pane,agent) {
                                    self.dock_status("rejected");
                                    self.show_toast(&err.to_string(),0xDB6D28);
                                }
                                self.feedback_finish();
                                continue;
                            }
                            if matches!(intent, ModelIntent::Clarify { .. }) {
                                self.dock_queue.clear();
                                self.dock_status("clarify");
                                self.clarify_pane(&raw_input);
                                self.show_toast("请选择目标面板，操作尚未执行", 0xDB6D28);
                                self.feedback_finish();
                                continue;
                            }
                            let steps = match super::panel_plan::semantic::model_steps(
                                intent, &raw_input, &self.layout, &self.scoped_registry()
                            ) {
                                Ok(steps) => steps,
                                Err(reason) => {
                                    self.dock_status("rejected");
                                    self.dock_queue.clear();
                                    if reason.contains("多个") {
                                        self.clarify_pane(&raw_input);
                                    }
                                    self.show_toast(&reason, 0xDB6D28);
                                    self.feedback_finish();
                                    continue;
                                }
                            };
                            self.execute_intent_queue(
                                steps,
                                &raw_input,
                                target_pane_at_submit,
                            );
                        }
                        Err(e) => {
                            self.dock_status("failed");
                            self.dock_queue.clear();
                            self.show_toast(&format!("推理失败: {e}"), 0xF85149);
                        }
                    }
                    self.feedback_finish();
                    self.advance_dock_queue();
                }
                AsyncResult::L2Summary { output_at, res, sample } => {
                    self.ui.bg_summarizing = false;
                    if let Ok((pid, SummaryOutcome::Ready(title))) = res {
                        if self.registry.accept_summary(pid, output_at, &title) {
                            if self.appearance.collect_title_feedback {
                                if let Some((agent, tail)) = sample {
                                    self.feedback.title(self.session_name.clone().unwrap_or_default(), pid, agent, &tail, title);
                                }
                            }
                            tracing::info!(pane = %pid, "已更新面板摘要");
                        }
                    }
                }
            }
        }

        // 每 500ms 提交一次快照，进程和会话探测在后台执行。
        if self.last_probe.elapsed() >= Duration::from_millis(500) {
            self.last_probe = Instant::now();
            self.checkpoint_view();
            while let Some(result) = self.retiring.try_join_next() {
                if let Err(e) = result {
                    tracing::warn!("后台回收面板失败 {e}");
                }
            }
            let latest = self.telemetry.latest();
            if latest.updated_ms != self.telemetry_snap.updated_ms {
                dirty = true;
                let tel_ms = latest.updated_ms.max(0) as u64;
                for (pid, pt) in &latest.panes {
                    if let Some(rec) = self.registry.get_mut(*pid) {
                        // 不允许上条命令的慢快照覆盖新的开始或结束事件。
                        if rec.command_epoch != pt.command_epoch || matches!(rec.activity, AgentActivity::Exited(_)) {
                            continue;
                        }
                        if rec.agent != pt.agent {
                            rec.context = Default::default();
                            rec.model_name.clear();
                            rec.thinking.clear();
                        }
                        if let Some(kind) = self.ui.notices.observe(*pid, pt.agent, pt.activity, now) {
                            notifications.push((*pid, pt.agent, kind));
                        }
                        rec.agent = pt.agent;
                        rec.activity = pt.activity;
                        if !pt.model_name.is_empty() {
                            rec.model_name = pt.model_name.clone();
                        }
                        if !pt.thinking.is_empty() {
                            rec.thinking = pt.thinking.clone();
                        }
                        if pt.context.used_tokens > 0 {
                            rec.context = pt.context.clone();
                        }
                        if let Some(live_cwd) = &pt.live_cwd {
                            let suppress_until = self
                                .last_cwd_override_ms
                                .get(pid)
                                .copied()
                                .unwrap_or(0)
                                .saturating_add(1500);
                            if !live_cwd.is_empty()
                                && rec.cwd != *live_cwd
                                && tel_ms > suppress_until
                            {
                                rec.cwd = live_cwd.clone();
                                rec.ls_preview = read_dir_preview(Path::new(live_cwd));
                            }
                        }
                    }
                }
                for (&agent, q) in &latest.quotas {
                    if let Some(rec) = self.registry.iter().filter(|r| r.agent == agent && agent.is_agent())
                        .min_by_key(|r| (r.id != self.layout.focused, r.id.0)) {
                        if self.ui.notices.quota(agent, q, now) {
                            notifications.push((rec.id, agent, notices::Kind::Quota));
                        }
                    }
                }
                self.telemetry_snap = latest;
            }

            let mut probe_inputs = Vec::new();
            for (pid, rt) in &self.panes {
                if self.ui.runs.jobs.contains_key(pid) { continue; }
                if let Some(rec) = self.registry.get_mut(*pid) {
                    if matches!(rec.activity, AgentActivity::Exited(_)) {
                        continue;
                    }
                    probe_inputs.push(PaneProbeInput {
                        id: *pid,
                        pid: rec.pid,
                        cwd: rec.cwd.clone(),
                        tail_lines: rt.vt.tail_plain_text(10),
                        command_running: rec.command_running,
                        command_epoch: rec.command_epoch,
                        last_exit_code: rec.last_exit_code,
                    });
                }
            }
            self.telemetry.update_panes(probe_inputs);
        }

        for (id, agent, kind) in notifications {
            let viewing = self.ui.window_focused && self.layout.focused == id;
            if self.ui.notices.push(id, agent, kind, now, viewing) && (self.session_name.is_some() || self.window.is_some()) {
                if let Some(item) = self.ui.notices.items.front() {
                    notices::desktop(item.clone(), self.proxy.clone());
                }
            }
            dirty = true;
        }
        dirty |= self.ui.notices.expire(now);
        if self.quit_armed.is_some_and(|t| t.elapsed() >= Duration::from_secs(3)) {
            self.quit_armed = None;
            dirty = true;
        }

        if self.last_summary_check.elapsed() >= Duration::from_secs(2) {
            self.last_summary_check = Instant::now();
            if self.model_enabled() && !self.ui.bg_summarizing && !self.ui.inferring {
                if let Some(cand_id) = self.registry.next_summary_candidate(now, 2000) {
                    if let (Some(rec), Some(rt)) =
                        (self.registry.get(cand_id), self.panes.get(&cand_id))
                    {
                        let tail = rt.vt.tail_plain_text(15);
                        if !tail.is_empty() {
                            self.ui.bg_summarizing = true;
                            let brain = self.brain.clone();
                            let tx = self.async_tx.clone();
                            let proxy = self.proxy.clone();
                            let ag = rec.agent;
                            let output_at = rec.last_output_ms;
                            let collect = self.appearance.collect_title_feedback;
                            let cwd = rec.cwd.clone();
                            if let Some(rt_h) = &self.rt {
                                rt_h.spawn(async move {
                                    let res = brain.summarize_pane(cand_id, ag, &cwd, &tail).await;
                                    let _ = tx.send(AsyncResult::L2Summary { output_at, res, sample: collect.then_some((ag, tail)) });
                                    let _ = proxy.send_event(UserEvent::Wake);
                                });
                            }
                        }
                    }
                }
            }
        }

        let expired = match &self.ui.inline_banner {
            Some(InlineBanner::Blocked { until_ms, .. }) => now >= *until_ms,
            _ => false,
        };
        if self.ui.toast.as_ref().is_some_and(|(_, _, until)| now >= *until) {
            self.ui.toast = None;
            dirty = true;
        }
        if expired {
            self.ui.inline_banner = None;
            dirty = true;
        }

        dirty
    }

    fn show_toast(&mut self, msg: &str, accent: u32) {
        self.ui.toast = Some((msg.to_owned(), accent, now_unix_ms() + 3000));
    }

    fn resolve_pane_ref(&self, s: &str) -> PaneId {
        if s == "cur" {
            self.layout.focused
        } else {
            PaneId::parse(s)
                .filter(|id| self.panes.contains_key(id))
                .unwrap_or(self.layout.focused)
        }
    }

    fn refresh_live_route_hint(&mut self) {
        let text = self.ui.dock_text.trim();
        if text.is_empty() {
            self.ui.live_route_hint = None;
            return;
        }
        if matches!(self.ui.input_mode, InputMode::ForceBash) {
            self.ui.live_route_hint = Some(LiveRouteHint::Bash);
            return;
        }
        if matches!(self.ui.input_mode, InputMode::ForceNl) {
            self.ui.live_route_hint = Some(if looks_like_spawn_hint(text) {
                LiveRouteHint::Spawn
            } else {
                LiveRouteHint::Nl
            });
            return;
        }
        match classify_input(text, self.ui.input_mode, &self.aliases) {
            DispatchDecision::Empty => self.ui.live_route_hint = None,
            DispatchDecision::NativePass { .. } => {
                self.ui.live_route_hint = Some(LiveRouteHint::Bash);
            }
            DispatchDecision::NlRoute { text: t } => {
                self.ui.live_route_hint = Some(if looks_like_spawn_hint(&t) {
                    LiveRouteHint::Spawn
                } else {
                    LiveRouteHint::Nl
                });
            }
        }
    }

    fn submit_dock_input(&mut self) {
        let raw = self.ui.dock_text.trim().to_string();
        if raw.is_empty() {
            return;
        }
        if self.dock_queue.len() >= 32 {
            self.show_toast("操作队列已满，请稍后再提交", 0xDB6D28);
            return;
        }
        if self.dock_history.last().map(|s| s.as_str()) != Some(raw.as_str()) {
            self.dock_history.push(raw.clone());
            if self.dock_history.len() > 100 {
                self.dock_history.remove(0);
            }
        }
        self.dock_history_idx = None;
        self.dock_draft.clear();
        self.ui.dock_text.clear();
        self.ui.dock_cursor_byte = 0;
        self.ui.live_route_hint = None;

        if matches!(self.ui.inline_banner, Some(InlineBanner::Blocked { .. })) {
            self.ui.inline_banner = None;
        }
        self.dock_queue.push_back((raw, self.ui.input_mode));
        self.advance_dock_queue();
        self.return_from_dock();
    }

    fn return_from_dock(&mut self) {
        // Only synchronous prompts retain keyboard focus. A later model response
        // must not turn a terminal Enter into an accidental confirmation.
        if self.ui.inline_banner.is_none() {
            self.ui.focus_target = FocusTarget::PaneTerminal(self.layout.focused);
            self.ui.ime_preedit = None;
        }
    }

    fn cancel_dock_queue(&mut self) {
        if matches!(self.ui.inline_banner,Some(InlineBanner::PendingCloseConfirm{..})){
            self.dock_status("cancelled");
        }
        self.dock_queue.clear();
        // 正在执行的推理仍由后台线程收尾，返回时不再执行其动作。
        self.discard_inference = self.ui.inferring;
        self.ui.inline_banner = None;
    }

    // 只排原文和提交时的输入模式。轮到该指令时再获取面板、工作目录和工具。
    fn advance_dock_queue(&mut self) {
        while !self.ui.inferring {
            match self.ui.inline_banner {
                Some(InlineBanner::PendingConfirm { .. }
                    | InlineBanner::ManualClose { .. }
                    | InlineBanner::PendingCloseConfirm { .. }
                    | InlineBanner::BusyPaneWarning { .. }) => return,
                Some(InlineBanner::Blocked { .. } | InlineBanner::PendingFix { .. }) => {
                    self.dock_queue.clear();
                    return;
                }
                _ => {}
            }
            let Some((raw, mode)) = self.dock_queue.pop_front() else { break };
            self.dispatch_dock_input(raw, mode);
            self.feedback_finish();
        }
    }

    fn dock_status(&mut self,code:&'static str){
        self.feedback.status(code);
        self.ui.dock_result=super::dock_status::ResultHint::new(code);
    }

    fn model_enabled(&self) -> bool {
        !self.model_failed && (self.cfg.model_path.is_some() || self.cfg.inference_port.is_some())
    }

    fn dispatch_dock_input(&mut self, raw: String, mode: InputMode) {
        let target_pane = self.layout.focused;
        let rec = self.registry.get(target_pane);
        let cwd = rec
            .map(|r| r.cwd.clone())
            .unwrap_or_else(|| self.cwd.to_string_lossy().into_owned());
        let files = rec.map(|r| r.ls_preview.clone()).unwrap_or_default();

        self.ui.dock_result=None;
        match classify_input(&raw, mode, &self.aliases) {
            DispatchDecision::Empty => {}
            DispatchDecision::NativePass { cmd, .. } => {
                let verdict = validate(&cmd, Path::new(&cwd), &files, &self.policy, &self.aliases);
                self.dispatch_exec(target_pane, &cmd, verdict, &raw, &cwd, &files);
            }
            DispatchDecision::NlRoute { text } => {
                self.feedback_begin(&raw);
                if self.route_project(&text) { return; }
                let offline = !self.model_enabled();
                if (offline || referent::needs_history(&text)) && self.route_reference(&text) { return; }
                if offline && self.route_handoff(&text) { return; }
                let scope = self.scoped_registry();
                if offline {
                    match super::panel_plan::local(&text, &self.layout, &scope) {
                        Ok(Some(steps)) => {
                            self.execute_intent_queue(steps, &text, target_pane);
                            return;
                        }
                        Err(message) => {
                            self.dock_status("rejected");
                            self.dock_queue.clear();
                            if message.contains("多个") {
                                self.clarify_pane(&text);
                            }
                            self.show_toast(&message, 0xDB6D28);
                            return;
                        }
                        Ok(None) => {}
                    }
                    self.dock_status("unavailable");
                    self.dock_queue.clear();
                    self.show_toast("模型不可用，请检查模型文件", 0xDB6D28);
                    return;
                }
                self.feedback.route("qwen");
                let submitted = self.layout.clone();
                self.ui.recalled_tools.clear();
                let rects = self.layout.all_rects();
                let panes_block = scope.format_panes_prompt(target_pane, &rects);
                let env = EnvSnapshot { cwd: ".".into(), ..Default::default() };
                let env_prefix = build_env_prefix(&panes_block, &env);

                self.ui.inferring = true;
                let brain = self.brain.clone();
                let tx = self.async_tx.clone();
                let proxy = self.proxy.clone();

                if let Some(rt_h) = &self.rt {
                    rt_h.spawn(async move {
                        let res = brain
                            .infer_once(env_prefix, env, vec![], text.clone(), None)
                            .await;
                        let _ = tx.send(AsyncResult::BrainInfer {
                            raw_input: text,
                            submitted,
                            res,
                        });
                        let _ = proxy.send_event(UserEvent::Wake);
                    });
                }
            }
        }
    }

    fn dispatch_exec(
        &mut self,
        target: PaneId,
        cmd: &str,
        verdict: Verdict,
        raw_input: &str,
        cwd: &str,
        files: &[String],
    ) {
        let cleaned = clean_cmd(cmd);
        let outcome = match verdict {
            Verdict::Allow => DispatchOutcome::Executed {
                pane: target.to_string(),
                cmd: cleaned.clone(),
                note: None,
            },
            Verdict::AutoFix { cmd: fixed, note } => {
                match validate(&fixed, Path::new(cwd), files, &self.policy, &self.aliases) {
                    Verdict::Allow => DispatchOutcome::Executed {
                        pane: target.to_string(),
                        cmd: fixed,
                        note: Some(note),
                    },
                    Verdict::Grey(r) => DispatchOutcome::PendingConfirm {
                        pane: target.to_string(),
                        preview: fixed,
                        risk: format!("{note} | {r}"),
                    },
                    Verdict::Block(r) => DispatchOutcome::Blocked { reason: r },
                    Verdict::Reject { reason, suggestion } => DispatchOutcome::PendingFix {
                        original: fixed,
                        candidates: suggestion.into_iter().collect(),
                        reason,
                    },
                    Verdict::AutoFix { cmd: f2, .. } => DispatchOutcome::Executed {
                        pane: target.to_string(),
                        cmd: f2,
                        note: Some(note),
                    },
                }
            }
            Verdict::Grey(r) => DispatchOutcome::PendingConfirm {
                pane: target.to_string(),
                preview: cleaned,
                risk: r,
            },
            Verdict::Block(r) => DispatchOutcome::Blocked { reason: r },
            Verdict::Reject { reason, suggestion } => DispatchOutcome::PendingFix {
                original: cleaned,
                candidates: suggestion.into_iter().collect(),
                reason,
            },
        };

        match outcome {
            DispatchOutcome::Executed { cmd, note, .. } => {
                if let Some(rec) = self.registry.get(target) {
                    if rec.is_busy_interactive() {
                        let fallback_cwd = PathBuf::from(&rec.cwd);
                        self.ui.inline_banner = Some(InlineBanner::BusyPaneWarning {
                            pane: target,
                            running_proc: rec.agent.as_str().to_string(),
                            cmd,
                            fallback_agent: AgentKind::Shell,
                            fallback_cwd,
                        });
                        return;
                    }
                }
                self.send_cmd_to_pane(target, &cmd, raw_input, "allow");
                if let Some(n) = note {
                    self.show_toast(&format!("[自动纠偏] {n}"), 0x3FB950);
                }
            }
            DispatchOutcome::PendingConfirm { preview, risk, .. } => {
                self.ui.inline_banner = Some(InlineBanner::PendingConfirm {
                    pane: target,
                    cmd: preview,
                    risk,
                });
            }
            DispatchOutcome::Blocked { reason } => {
                self.ui.dock_text = raw_input.to_string();
                self.ui.dock_cursor_byte = self.ui.dock_text.len();
                self.refresh_live_route_hint();
                self.show_toast(&reason, 0xF85149);
                self.ui.inline_banner = Some(InlineBanner::Blocked {
                    until_ms: now_unix_ms() + 3000,
                });
            }
            DispatchOutcome::PendingFix {
                original,
                candidates,
                reason,
            } => {
                self.show_toast(&reason, 0xDB6D28);
                self.ui.inline_banner = Some(InlineBanner::PendingFix {
                    original,
                    candidates,
                });
            }
            _ => {}
        }
    }

    fn execute_intent_queue(
        &mut self,
        steps: Vec<ModelIntent>,
        raw_input: &str,
        _fallback_pane: PaneId,
    ) {
        self.feedback.plan(&steps);
        let plan = match super::panel_plan::Plan::check(&self.layout, steps, raw_input) {
            Ok(plan) => plan,
            Err(reason) => {
                self.dock_status("rejected");
                self.dock_queue.clear();
                self.show_toast(&reason, 0xDB6D28);
                return;
            }
        };
        let mut completed=0;
        if let Err(e) = self.apply_counted(plan, raw_input,&mut completed) {
            self.dock_status(if completed>0 {"partial"}else{"failed"});
            self.dock_queue.clear();
            self.show_toast(&e.to_string(), 0xF85149);
        }else if self.ui.inline_banner.is_none(){
            self.dock_status("applied");
        }
    }

    fn apply_plan(&mut self, plan: super::panel_plan::Plan, raw_input: &str) -> Result<()> {
        self.apply_counted(plan,raw_input,&mut 0)
    }

    fn apply_counted(&mut self,plan:super::panel_plan::Plan,raw_input:&str,completed:&mut usize)->Result<()>{
        let before = self.layout.clone();
        let result = self.run_plan(plan, raw_input,completed);
        // Partial execution can leave successful steps even if a later spawn failed.
        self.layout.commit_layout(&before, "布局指令");
        result
    }

    fn run_plan(&mut self, mut plan: super::panel_plan::Plan, raw_input:&str,completed:&mut usize) -> Result<()> {
        let total = plan.pending.len();
        let mut last_ui_summary: Option<String> = None;
        while let Some(step_intent) = plan.next() {
            match step_intent {
                ModelIntent::Spawn { layout, dir, region, target, agent, .. } => {
                    let anchor = target.as_deref().map(|s| self.resolve_pane_ref(s));
                    let dest = anchor.unwrap_or(self.layout.focused);
                    let cwd = self.registry.get(dest).map(|r| PathBuf::from(&r.cwd)).unwrap_or_else(|| self.cwd.clone());
                    let cmd = self.with_pi_binding(build_agent_launch_cmd(agent, None, None, ""));
                    let result = if layout == SpawnLayout::Current {
                        self.spawn_in_current_pane(dest, agent, &cwd, &cmd, raw_input)
                    } else {
                        self.spawn_pane_with(layout, dir, region, anchor, agent, &cwd, &cmd).map(|_| ())
                    };
                    if let Err(e) = result {
                        plan.fail();
                        anyhow::bail!("启动失败 {e}");
                    }
                }
                ModelIntent::Ui {
                    pane,
                    op,
                    target,
                    region,
                    dir,
                    step,
                } => {
                    let pid = self.resolve_pane_ref(&pane);
                    let tgt = target.as_deref().map(|t| self.resolve_pane_ref(t));
                    if op == UiOp::Close {
                        // 模型可能选中错误的面板，关闭前始终显示目标供用户核对。
                        let running = self.registry.get(pid)
                            .map(|rec| rec.agent.as_str().to_string())
                            .unwrap_or_else(|| "shell".into());
                        self.ui.inline_banner = Some(InlineBanner::PendingCloseConfirm {
                            pane: pid,
                            running,
                            remaining_steps: plan.pending.into_iter().collect(),
                            raw_input: raw_input.to_string(),
                        });
                        return Ok(());
                    }
                    let before_split = (op == UiOp::Split).then(|| self.layout.clone());
                    match self.layout.apply_ui(pid, op, tgt, region, dir, step) {
                        Ok(out) => {
                            if let Some(new_id) = out.spawned {
                                let base_cwd = self
                                    .registry
                                    .get(pid)
                                    .map(|r| PathBuf::from(&r.cwd))
                                    .unwrap_or_else(|| self.cwd.clone());
                                if let Err(e) = self.init_pane_runtime(new_id, AgentKind::Shell, &base_cwd, "") {
                                    if let Some(before) = before_split {
                                        self.layout = before;
                                    }
                                    plan.fail();
                                    anyhow::bail!("分屏失败: {e}");
                                }
                            }
                            if let Some(closed_id) = out.closed {
                                self.close_pane_runtime(closed_id);
                            }
                            self.apply_view_op(op);
                            self.sync_terminal_focus();
                            last_ui_summary = Some(out.summary);
                        }
                        Err(e) => {
                            plan.fail();
                            anyhow::bail!("布局操作失败: {e}");
                        }
                    }
                }
                _ => {
                    plan.fail();
                    anyhow::bail!("非法操作");
                }
            }
            *completed+=1;
        }
        if let Some(sum) = last_ui_summary.filter(|s| !s.is_empty() && total == 1) {
            self.show_toast(&sum, 0x3FB950);
        }
        Ok(())
    }

    fn apply_view_op(&mut self, op: UiOp) {
        if matches!(op, UiOp::Notices | UiOp::Files | UiOp::Git | UiOp::Picker) {
            self.ui.notices.open = false;
            self.ui.picker = None;
            self.ui.git_picker = None;
            self.ui.explorer.close();
            self.ui.help_overlay_open = false;
            self.ui.agent_menu_open = false;
        }
        match op {
            UiOp::SidebarOn => self.ui.sidebar_expanded = true,
            UiOp::SidebarOff => {
                self.ui.explorer.close();
                self.ui.sidebar_expanded = false;
            }
            UiOp::Files => {
                self.ui.explorer.open(&self.ui.shell_sidebar, self.ui.sidebar_scroll);
                self.refresh_sidebar_if_needed(true);
            }
            UiOp::Notices => self.ui.notices.toggle(),
            UiOp::Git => self.open_git(),
            UiOp::Picker => self.ui.picker = Some(super::picker::Picker::new(&self.layout, self.layout.focused)),
            UiOp::ReadAll => { for id in self.layout.all_panes() { self.ui.notices.read(id); } },
            UiOp::Mute | UiOp::Unmute => {
                self.ui.notices.muted = op == UiOp::Mute;
                self.show_toast(if self.ui.notices.muted { "已开启免打扰" } else { "已恢复通知" }, 0x58A6FF);
            }
            _ => (),
        }
    }

    fn spawn_in_current_pane(
        &mut self,
        dest: PaneId,
        agent: AgentKind,
        cwd: &Path,
        launch_cmd: &str,
        raw_input: &str,
    ) -> Result<()> {
        if let Some(rec) = self.registry.get(dest) {
            anyhow::ensure!(!self.ui.runs.jobs.contains_key(&dest), "运行面板不支持原地替换");
            // An idle Agent still owns its PTY. Keep it behind the new tab.
            if rec.agent.is_agent() || rec.is_alt_screen || rec.command_running
                || rec.pid.is_some_and(nlsh_telemetry::proc_bind::foreground_command)
                || matches!(rec.activity, AgentActivity::Exited(_)) {
                if matches!(rec.activity, AgentActivity::Idle | AgentActivity::Online | AgentActivity::WaitingInput | AgentActivity::Exited(_)) {
                    self.spawn_pane_with(SpawnLayout::Stack, None, None, Some(dest), agent, cwd, launch_cmd)?;
                    self.show_toast("已在原位置打开，原会话保留在标签页", 0x58A6FF);
                    return Ok(());
                }
                self.ui.inline_banner = Some(InlineBanner::BusyPaneWarning {
                    pane: dest,
                    running_proc: rec.agent.as_str().to_string(),
                    cmd: launch_cmd.to_string(),
                    fallback_agent: agent,
                    fallback_cwd: cwd.to_path_buf(),
                });
                return Ok(());
            }
        }

        // Keep the idle shell intact until the replacement process has spawned.
        if agent.is_agent() {
            let previous = self.registry.get(dest).cloned()
                .ok_or_else(|| anyhow::anyhow!("原面板已关闭"))?;
            self.init_pane_runtime(dest, agent, cwd, launch_cmd)?;
            if let Some(rec) = self.registry.get_mut(dest) {
                rec.manual_title = previous.manual_title;
                rec.command_epoch = previous.command_epoch.wrapping_add(1);
            }
            self.ui.selection = None;
            self.ui.notices.remove(dest);
            self.last_cwd_override_ms.remove(&dest);
        } else if !launch_cmd.is_empty() {
            if let Some(rt) = self.panes.get(&dest) {
                rt.pty.write_line(launch_cmd);
            }
        }
        self.layout.apply_spawn(SpawnLayout::Current, None, None, Some(dest));
        self.activate_terminal();
        if !launch_cmd.is_empty() {
            let audit_path = self.cfg.audit_log_path.clone();
            let entry = AuditEntry {
                ts: now_unix_ms() / 1000,
                pane: dest.to_string(),
                input: raw_input.to_string(),
                command: launch_cmd.to_owned(),
                risk: "spawn_current".to_string(),
                confirmed: Some(true),
                exit_code: None,
            };
            if let Some(rt_h) = &self.rt {
                rt_h.spawn(async move {
                    let _ = write_audit(&audit_path, &entry).await;
                });
            }
        }
        self.show_toast(
            &format!("已在当前面板 {dest} 启动 {}", agent.display_name()),
            agent.brand_color_hex(),
        );
        Ok(())
    }

    fn spawn_pane_with(
        &mut self,
        layout: SpawnLayout,
        dir: Option<Dir>,
        region: Option<nlsh_core::Region>,
        target: Option<PaneId>,
        agent: AgentKind,
        cwd: &Path,
        launch_cmd: &str,
    ) -> Result<PaneId> {
        let layout = if layout == SpawnLayout::Current {
            SpawnLayout::Split
        } else {
            layout
        };
        anyhow::ensure!(self.layout.pane_count() < 32, "工程面板已满");
        anyhow::ensure!(target.is_none_or(|id| self.layout.contains(id)), "目标面板已关闭");
        let before = self.layout.clone();
        let new_id = self.layout.apply_spawn(layout, dir, region, target);
        if let Err(e) = self.init_pane_runtime(new_id, agent, cwd, launch_cmd) {
            self.layout = before;
            return Err(e);
        }
        if agent.is_agent() || matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_)) {
            self.activate_terminal();
        }
        self.layout.commit_layout(&before, "新建面板");
        // The focused pane itself is the success feedback.
        self.hits.clear();
        Ok(new_id)
    }

    fn init_pane_runtime(
        &mut self,
        id: PaneId,
        agent: AgentKind,
        cwd: &Path,
        launch_cmd: &str,
    ) -> Result<()> {
        if agent.is_agent() {
            // Launch recipes are shell-quoted argument lists, never shell programs.
            let args = shlex::split(launch_cmd).filter(|v| !v.is_empty())
                .ok_or_else(|| anyhow::anyhow!("无效的 Agent 启动参数"))?;
            self.init_with_agent(id, agent, cwd, "", &args, Vec::new())
        } else {
            self.init_with_agent(id, agent, cwd, launch_cmd, &[], Vec::new())
        }
    }

    fn init_with_agent(&mut self, id: PaneId, agent: AgentKind, cwd: &Path,
                       launch_cmd: &str, argv: &[String], sources: Vec<nlsh_telemetry::history::Reference>) -> Result<()> {
        self.init_logged(id, agent, cwd, launch_cmd, argv, sources, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn init_logged(&mut self, id: PaneId, agent: AgentKind, cwd: &Path,
                   launch_cmd: &str, argv: &[String], sources: Vec<nlsh_telemetry::history::Reference>,
                   log: Option<std::fs::File>) -> Result<()> {
        let logging = log.is_some();
        let pty = PanePty::spawn_logged(
            id,
            &self.cfg.shell,
            cwd,
            80,
            24,
            self.pty_tx.clone(),
            Some(Arc::clone(&self.wake_cb)), argv, sources, log,
        )?;
        if let Some(runtime) = self.rt.as_ref().filter(|_| !logging) {
            pty.watch_exit(runtime, self.pty_tx.clone(), self.wake_cb.clone());
        }
        let mut rec = PaneRecord::new(id, cwd.to_string_lossy().into_owned());
        rec.pid = pty.child_pid;
        rec.agent = agent;
        rec.ls_preview = self.registry.iter().find(|r| Path::new(&r.cwd) == cwd)
            .map(|r| r.ls_preview.clone()).unwrap_or_else(|| read_dir_preview(cwd));
        rec.l1_title = if agent.is_agent() {
            format!("{} 会话", agent.display_name())
        } else {
            "Shell 终端".into()
        };
        if !launch_cmd.is_empty() {
            pty.write_line(launch_cmd);
        }
        self.registry.insert(rec);
        self.launches.record(agent);
        self.ui.starting.insert(id, now_unix_ms());
        let previous = self.panes.insert(
            id,
            PaneRuntime {
                pty,
                vt: AlacrittyVtBackend::new(80, 24),
            },
        );
        if let Some(old) = previous {
            self.last_pane_sizes.retain(|(pid, _, _)| *pid != id);
            self.retire_runtime(old);
        }
        Ok(())
    }

    // Ownership moves off the event loop. PanePty::drop sends HUP, waits for
    // the child and releases the PTY. Large scrollback buffers also drop here.
    fn retire_runtime(&mut self, pane: PaneRuntime) {
        pane.pty.stop_output();
        if let Some(runtime) = &self.rt {
            self.retiring.spawn_blocking_on(move || drop(pane), runtime.handle());
        }
    }

    fn close_pane_runtime(&mut self, id: PaneId) {
        self.remove_run(id);
        self.ui.starting.remove(&id);
        self.grids.remove(&id);
        if let Some(pane) = self.panes.remove(&id) {
            self.retire_runtime(pane);
        }
        self.last_cwd_override_ms.remove(&id);
        self.last_pane_sizes.retain(|(pid, _, _)| *pid != id);
        self.ui.locked_panes.remove(&id);
        self.ui.notices.remove(id);
        self.registry.remove(id);
        if self.ui.picker.as_mut().is_some_and(|picker| picker.remove(id)) { self.ui.picker = None; }
        if self.ui.projects.editor.as_ref().is_some_and(|e| e.id == Some(id)) {
            self.ui.projects.editor = None;
        }
        if matches!(&self.ui.inline_banner,
            Some(InlineBanner::PendingConfirm { pane, .. }
                | InlineBanner::ManualClose { pane, .. }
                | InlineBanner::PendingCloseConfirm { pane, .. }
                | InlineBanner::BusyPaneWarning { pane, .. }) if *pane == id)
        {
            self.ui.inline_banner = None;
            self.dock_queue.clear();
        }
        if self.ui.selection.map(|s| s.pane == id).unwrap_or(false) {
            self.ui.selection = None;
        }
        if matches!(self.ui.focus_target, FocusTarget::PaneTerminal(p) if p == id) {
            self.activate_terminal();
        }
    }

    fn activate_terminal(&mut self) {
        let id = self.layout.focused;
        if self.ui.focus_target != FocusTarget::PaneTerminal(id) {
            self.ui.ime_preedit = None;
            self.ui.selection = None;
            self.selecting_pane = None;
        }
        self.ui.focus_target = FocusTarget::PaneTerminal(id);
    }

    fn sync_terminal_focus(&mut self) {
        if matches!(self.ui.focus_target, FocusTarget::PaneTerminal(_)) {
            self.activate_terminal();
        }
    }

    fn finish_resize(&mut self, cancel: bool) {
        self.ui.dragging_divider = false;
        if let Some(drag) = self.drag.take() {
            if cancel || self.layout.root == drag.before.root {
                self.layout = drag.before;
            } else {
                self.layout.commit_layout(&drag.before, "调整分隔线");
            }
        }
    }

    fn navigate_layout(&mut self, redo: bool) {
        if self.ui.inline_banner.is_some() || self.drag.is_some() || self.reorder.is_some() {
            return;
        }
        let hidden = self.layout.hidden.len();
        let label = if redo { self.layout.redo_layout() } else { self.layout.undo_layout() };
        let verb = if redo { "重做" } else { "撤销" };
        let Some(label) = label else {
            self.show_toast(&format!("没有可{verb}的布局"), 0x8B949E);
            return;
        };
        self.cancel_dock_queue();
        self.hits.clear();
        self.pane_body_rects.clear();
        self.selecting_pane = None;
        self.ui.selection = None;
        self.ui.ime_preedit = None;
        self.activate_terminal();
        if self.layout.hidden.len() > hidden {
            self.show_toast(&format!("已{verb}{label} · 面板仍在后台，Alt+P 查看"), 0x58A6FF);
        } else {
            self.ui.toast = None;
        }
    }

    fn manual_close_pending(&self) -> bool {
        matches!(self.ui.inline_banner, Some(InlineBanner::ManualClose { .. }))
    }

    fn request_close_pane(&mut self, pid: PaneId) {
        if !self.layout.contains(pid) || self.ui.inline_banner.is_some() { return; }
        let Some(rec) = self.registry.get(pid) else { return };
        let ends_session = self.panes.len() == 1;
        let mut reason = if rec.is_busy_interactive() || rec.command_running
            || rec.pid.is_some_and(nlsh_telemetry::proc_bind::foreground_command)
        {
            format!("将终止 {} 的前台任务", rec.agent.display_name())
        } else {
            String::new()
        };
        if ends_session {
            if !reason.is_empty() { reason.push_str("，"); }
            reason.push_str("关闭最后一个面板将结束会话");
        }
        if !reason.is_empty() {
            self.cancel_dock_queue();
            self.ui.inline_banner = Some(InlineBanner::ManualClose { pane: pid, reason, ends_session });
            self.hits.clear();
            return;
        }
        self.finish_manual_close(pid, false);
    }

    fn finish_manual_close(&mut self, pid: PaneId, ends_session: bool) {
        if !self.layout.contains(pid) || !self.panes.contains_key(&pid) { return; }
        if self.panes.len() == 1 {
            if ends_session {
                let _ = self.proxy.send_event(UserEvent::Quit);
            } else {
                // Another PTY exited while the user was reading the prompt.
                self.request_close_pane(pid);
            }
        } else if let Err(e) = self.retire_pane(pid) {
            self.show_toast(&format!("关闭失败 {e}"), 0xF85149);
        }
    }

    fn send_cmd_to_pane(&mut self, pane: PaneId, cmd: &str, raw_input: &str, risk: &str) {
        if let Some(rt) = self.panes.get_mut(&pane) {
            rt.vt.scroll_to_bottom();
            rt.pty.write_line(cmd);
        }
        let audit_path = self.cfg.audit_log_path.clone();
        let entry = AuditEntry {
            ts: now_unix_ms() / 1000,
            pane: pane.to_string(),
            input: raw_input.to_string(),
            command: cmd.to_string(),
            risk: risk.to_string(),
            confirmed: Some(true),
            exit_code: None,
        };
        if let Some(rt_h) = &self.rt {
            rt_h.spawn(async move {
                let _ = write_audit(&audit_path, &entry).await;
            });
        }
    }

    fn confirm_inline_banner(&mut self, secondary: bool) {
        let Some(banner) = self.ui.inline_banner.take() else { return };
        match banner {
            InlineBanner::ManualClose { pane, ends_session, .. } => {
                self.finish_manual_close(pane, ends_session);
                return;
            }
            InlineBanner::PendingConfirm { pane, cmd, .. } => {
                self.send_cmd_to_pane(pane, &cmd, &cmd, "grey");
            }
            InlineBanner::PendingCloseConfirm {
                pane,
                remaining_steps,
                raw_input,
                ..
            } => {
                let result = self.layout.apply_ui(pane, UiOp::Close, None, None, None, None);
                if let Ok(out) = result {
                    if let Some(c) = out.closed {
                        self.close_pane_runtime(c);
                    }
                    if !remaining_steps.is_empty() {
                        self.execute_intent_queue(remaining_steps, &raw_input, self.layout.focused);
                    } else {
                        self.dock_status("applied");
                        self.show_toast(&out.summary, 0x3FB950);
                    }
                } else if let Err(e) = result {
                    self.dock_queue.clear();
                    self.dock_status("failed");
                    self.show_toast(&format!("关闭失败: {e}"), 0xF85149);
                }
            }
            InlineBanner::BusyPaneWarning {
                pane,
                cmd,
                fallback_agent,
                fallback_cwd,
                ..
            } => {
                if secondary {
                    if !cmd.is_empty() {
                        self.send_cmd_to_pane(pane, &cmd, &cmd, "forced_busy");
                    }
                } else {
                    if let Err(e) = self.spawn_pane_with(
                        SpawnLayout::Split,
                        Some(Dir::Right),
                        None,
                        Some(pane),
                        fallback_agent,
                        &fallback_cwd,
                        &cmd,
                    ) {
                        self.dock_queue.clear();
                        self.show_toast(&format!("开面板失败: {e}"), 0xF85149);
                    }
                }
            }
            InlineBanner::PendingFix { .. }
            | InlineBanner::Blocked { .. } => {}
        }
        self.advance_dock_queue();
        if self.ui.dock_text.is_empty() { self.return_from_dock(); }
    }

    fn hit_cell_at(&self, pane: PaneId, pos: (f32, f32)) -> Option<(usize, usize)> {
        let (_, r, cw, lh) = self.pane_body_rects.iter().find(|(id, _, _, _)| *id == pane)?;
        if *cw <= 0.0 || *lh <= 0.0 {
            return None;
        }
        let col = ((pos.0 - r[0]) / *cw).floor().max(0.0) as usize;
        let row = ((pos.1 - r[1]) / *lh).floor().max(0.0) as usize;
        Some((row, col))
    }

    fn pane_at_pos(&self, pos: (f32, f32)) -> Option<PaneId> {
        self.pane_body_rects
            .iter()
            .find(|(_, r, _, _)| {
                pos.0 >= r[0] - 10.0
                    && pos.0 <= r[0] + r[2] + 10.0
                    && pos.1 >= r[1] - 32.0
                    && pos.1 <= r[1] + r[3] + 10.0
            })
            .map(|(id, _, _, _)| *id)
    }

    fn extract_selected_text(&self, sel: PaneSelection) -> String {
        let Some(rt) = self.panes.get(&sel.pane) else {
            return String::new();
        };
        let grid = rt.vt.snapshot();
        if grid.rows == 0 || grid.cols == 0 {
            return String::new();
        }
        let ((sr, sc), (er, ec)) = sel.normalized_range();
        let max_r = (grid.rows as usize).saturating_sub(1);
        let max_c = (grid.cols as usize).saturating_sub(1);
        let sr = sr.min(max_r);
        let er = er.min(max_r);
        let mut lines = Vec::new();
        for r in sr..=er {
            let c_start = if r == sr { sc.min(max_c) } else { 0 };
            let c_end = if r == er { ec.min(max_c) } else { max_c };
            let mut s = String::new();
            for c in c_start..=c_end {
                let idx = r * grid.cols as usize + c;
                if let Some(cell) = grid.cells.get(idx) {
                    if !cell.wide_spacer {
                        s.push(cell.ch);
                    }
                }
            }
            lines.push(s.trim_end().to_string());
        }
        lines.join("\n").trim_end_matches('\n').to_string()
    }

    fn copy_selection(&mut self) -> bool {
        let Some(sel) = self.ui.selection else { return false };
        if sel.is_empty() {
            return false;
        }
        let txt = self.extract_selected_text(sel);
        if txt.is_empty() {
            return false;
        }
        let char_cnt = txt.chars().count();
        clipboard_copy(txt);
        self.show_toast(&format!("已复制 {char_cnt} 个字符到剪贴板"), 0x58A6FF);
        true
    }

    fn paste_from_clipboard(&mut self) {
        let Some(txt) = clipboard_paste() else {
            self.show_toast("剪贴板为空或无可用 wl-paste/xsel", 0xD29922);
            return;
        };
        if txt.is_empty() {
            return;
        }
        match self.ui.focus_target {
            FocusTarget::CommandDock => {
                let single_line = txt.replace(['\r', '\n'], " ");
                let idx = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                self.ui.dock_text.insert_str(idx, &single_line);
                self.ui.dock_cursor_byte = idx + single_line.len();
                self.refresh_live_route_hint();
            }
            FocusTarget::PaneTerminal(pid) => {
                if let Some(rt) = self.panes.get_mut(&pid) {
                    rt.vt.scroll_to_bottom();
                    if txt.contains('\n') {
                        let mut payload = b"\x1b[200~".to_vec();
                        payload.extend_from_slice(txt.as_bytes());
                        payload.extend_from_slice(b"\x1b[201~");
                        rt.pty.write_bytes(&payload);
                    } else {
                        rt.pty.write_bytes(txt.as_bytes());
                    }
                }
            }
        }
    }

    fn update_hover_cursor(&mut self, pos: (f32, f32)) {
        let icon = if let Some((_,cursor))=super::chrome::edge(&self.ui,pos){cursor}
        else if super::chrome::button(&self.ui,pos).is_some(){CursorIcon::Pointer}
        else if self.reorder.is_some() {
            CursorIcon::Grabbing
        } else if let Some(d) = &self.drag {
            match d.axis {
                Axis::Vertical => CursorIcon::ColResize,
                Axis::Horizontal => CursorIcon::RowResize,
            }
        } else if self.selecting_pane.is_some() {
            CursorIcon::Text
        } else {
            let hit = self
                .hits
                .iter()
                .rev()
                .find(|h| {
                    pos.0 >= h.rect[0]
                        && pos.0 <= h.rect[0] + h.rect[2]
                        && pos.1 >= h.rect[1]
                        && pos.1 <= h.rect[1] + h.rect[3]
                })
                .map(|h| &h.target);
            match hit {
                Some(HitTarget::Divider { axis: Axis::Vertical, .. }) => CursorIcon::ColResize,
                Some(HitTarget::Divider { axis: Axis::Horizontal, .. }) => CursorIcon::RowResize,
                Some(HitTarget::PaneHeader(_)) if self.ui.motion.panes.len() > 1 => CursorIcon::Grab,
                Some(HitTarget::PaneBody(_)) | Some(HitTarget::DockArea) => CursorIcon::Text,
                Some(HitTarget::HelpOverlay)
                | Some(HitTarget::AgentMenuOverlay)
                | Some(HitTarget::SidebarArea) => CursorIcon::Default,
                Some(_) => CursorIcon::Pointer,
                None => CursorIcon::Default,
            }
        };
        if icon != self.last_cursor {
            self.last_cursor = icon;
            if let Some(w) = &self.window {
                w.set_cursor(icon);
            }
        }
    }

    fn open_settings(&mut self) {
        self.ui.agent_menu_open = false;
        self.ui.help_overlay_open = false;
        self.ui.ime_preedit = None;
        let mut editor=settings::Editor::new(&self.appearance,&self.atlas);
        editor.model_locked=self.model_override;
        editor.model_default=if let Some(port)=self.model_base.inference_port{
            format!("localhost:{port}")
        }else if let Some(path)=&self.model_base.model_path{
            if path.is_file(){path.file_name().unwrap_or_default().to_string_lossy().into_owned()}else{"未找到模型".into()}
        }else{"已禁用".into()};
        if self.model_override {editor.model_default.push_str(" · 启动参数");}
        if self.model_failed {editor.error=Some("模型加载失败");}
        self.ui.settings=Some(editor);
    }

    fn adjust_settings(&mut self, action: usize) {
        let Some(mut editor) = self.ui.settings.take() else { return };
        match action {
            0..=11 => editor.step(action/2, if action%2 == 0 { -1 } else { 1 }),
            12 => editor.draft = settings::Appearance::default(),
            13 => {
                editor.before.apply(&mut self.atlas, &mut self.ui);
                return;
            }
            14 => match editor.draft.save(&settings::path()) {
                Ok(()) => {
                    let changed=editor.draft.model_enabled!=self.appearance.model_enabled || editor.draft.model_path!=self.appearance.model_path;
                    self.appearance = editor.draft;
                    if !self.model_override && (changed || self.model_failed) { self.switch_model(); }
                    if !self.appearance.collect_feedback { self.feedback.cancel(); }
                    self.show_toast("设置已保存", 0x34D399);
                    return;
                }
                Err(err) => {
                    tracing::warn!("保存外观配置失败 {err}");
                    editor.error = Some("配置保存失败");
                }
            },
            _ => {}
        }
        editor.draft.apply(&mut self.atlas, &mut self.ui);
        self.ui.settings = Some(editor);
    }

    fn settings_key(&mut self, key: &Key, repeat: bool) {
        let Some(editor) = &mut self.ui.settings else { return };
        if self.mods==ModifiersState::CONTROL && matches!(key,Key::Character(c) if c.eq_ignore_ascii_case("v")) {
            if editor.row==5 && !editor.model_locked && !repeat{
                let path=nlsh_core::config::expand_tilde(Path::new(clipboard_paste().unwrap_or_default().trim()));
                if path.is_absolute() && path.extension().is_some_and(|s|s.eq_ignore_ascii_case("gguf")) && path.is_file(){
                    editor.draft.model_enabled=true;
                    editor.draft.model_path=Some(path);
                    editor.error=None;
                }else{editor.error=Some("请粘贴有效的 GGUF 文件路径");}
            }
            return;
        }
        let action = editor.row * 2;
        match key {
            Key::Named(NamedKey::Enter) if !repeat => self.adjust_settings(14),
            Key::Named(NamedKey::Escape) => self.adjust_settings(13),
            Key::Named(NamedKey::ArrowLeft) => self.adjust_settings(action),
            Key::Named(NamedKey::ArrowRight) => self.adjust_settings(action+1),
            Key::Named(NamedKey::ArrowDown | NamedKey::Tab) => editor.row = (editor.row+1)%6,
            Key::Named(NamedKey::ArrowUp) => editor.row = (editor.row+5)%6,
            Key::Character(c) => match c.to_ascii_lowercase().as_str() {
                "j" => editor.row = (editor.row+1)%6,
                "k" => editor.row = (editor.row+5)%6,
                "h" => self.adjust_settings(action),
                "l" => self.adjust_settings(action+1),
                _ => {}
            },
            _ => {}
        }
    }

    fn scale_terminal_font(&mut self, delta: f32) {
        let next = (self.atlas.mono_font_size + delta).clamp(10.0, 24.0);
        self.atlas.set_font_size(next);
        self.show_toast(&format!("终端字号: {:.1}px", self.atlas.mono_font_size), 0x58A6FF);
    }

    fn reset_terminal_font(&mut self) {
        self.atlas.set_font_size(self.appearance.size);
        self.show_toast(&format!("终端字号已重置为 {:.1}px", self.appearance.size), 0x58A6FF);
    }

    fn choose_pane(&mut self, id: PaneId) {
        self.ui.picker = None;
        let reveal = self.layout.hidden.contains(&id).then(|| self.layout.clone());
        if self.panes.contains_key(&id)
            && self.layout.apply_ui(id, UiOp::Focus, None, None, None, None).is_ok()
        {
            if let Some(before) = reveal {
                self.layout.commit_layout(&before, "调出面板");
            }
            self.activate_terminal();
            self.ui.selection = None;
        }
    }

    fn jump_notice(&mut self, pane: PaneId) {
        self.ui.explorer.close();
        self.ui.notices.open = false;
        self.ui.git_picker = None;
        self.ui.agent_menu_open = false;
        self.ui.help_overlay_open = false;
        if let Some(name) = self.project_for(pane) {
            if let Err(e) = self.switch_to(&name) {
                self.show_toast(&e.to_string(), 0xDB6D28);
                return;
            }
        }
        self.ui.notices.read(pane);
        self.choose_pane(pane);
    }

    fn notice_key(&mut self, key: &Key, alt: bool, shift: bool, repeat: bool) -> bool {
        if alt && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("n")) {
            if repeat { return true; }
            if shift {
                if let Some(id) = self.ui.notices.next() {
                    self.jump_notice(id);
                } else if self.ui.inline_banner.is_none() {
                    self.show_toast("没有未读通知", 0x9BA4B5);
                }
            } else {
                self.ui.picker = None;
                self.ui.git_picker = None;
                self.ui.ime_preedit = None;
                self.ui.agent_menu_open = false;
                self.ui.help_overlay_open = false;
                self.ui.notices.toggle();
            }
            return true;
        }
        let center = &mut self.ui.notices;
        if !center.open { return false; }
        match key {
            Key::Named(NamedKey::Escape) => center.open = false,
            Key::Named(NamedKey::ArrowUp) => center.step(-1),
            Key::Named(NamedKey::ArrowDown) => center.step(1),
            Key::Named(NamedKey::Enter) => {
                if let Some(pane) = center.items.get(center.selected).map(|n| n.pane) {
                    self.jump_notice(pane);
                }
            }
            Key::Character(c) if c == "j" => center.step(1),
            Key::Character(c) if c == "k" => center.step(-1),
            Key::Character(c) if c.eq_ignore_ascii_case("m") && !repeat => center.muted = !center.muted,
            Key::Character(c) if c.eq_ignore_ascii_case("a") => center.read_all(),
            _ => {}
        }
        true
    }

    fn file_action(&mut self,kind:file_ops::Kind){
        let e=&mut self.ui.explorer;
        let data=&self.ui.shell_sidebar;
        let paths=e.targets(data);
        if paths.is_empty(){return;}
        e.space_down=false;
        let d=file_ops::Dialog::new(kind,PathBuf::from(&data.cwd),paths.clone());
        let id=d.id;
        e.dialog=Some(d);
        let tx=self.async_tx.clone();
        let wake=self.wake_cb.clone();
        std::thread::spawn(move||{
            let _=tx.send(AsyncResult::FilePreview(id,file_ops::inspect(paths)));
            wake();
        });
    }

    fn confirm_file_action(&mut self,confirm:bool){
        let Some(d)=&mut self.ui.explorer.dialog else{return;};
        if d.busy{return;}
        if !confirm || d.kind==file_ops::Kind::Info {
            self.ui.explorer.dialog=None;
            return;
        }
        if !d.ready(){return;}
        let targets=match d.plan(){Ok(t)=>t,Err(err)=>{d.message=err.to_string();return;}};
        let job=d.clone();
        d.busy=true;
        d.message.clear();
        let tx=self.async_tx.clone();
        let wake=self.wake_cb.clone();
        std::thread::spawn(move||{
            let _=tx.send(AsyncResult::FileDone(job.id,job.execute(targets)));
            wake();
        });
    }

    fn file_dialog_key(&mut self,key:&Key,repeat:bool){
        let Some(d)=&mut self.ui.explorer.dialog else{return;};
        if d.busy{return;}
        let edit=d.kind==file_ops::Kind::Rename;
        match key{
            Key::Named(NamedKey::Escape) if !repeat=>self.confirm_file_action(false),
            Key::Named(NamedKey::Enter) if !repeat && (d.kind!=file_ops::Kind::Trash || self.mods==ModifiersState::CONTROL)=>self.confirm_file_action(true),
            Key::Named(NamedKey::ArrowDown)=>d.step(1),
            Key::Named(NamedKey::ArrowUp)=>d.step(-1),
            Key::Named(NamedKey::PageDown)=>d.step(5),
            Key::Named(NamedKey::PageUp)=>d.step(-5),
            Key::Character(c) if !edit && c=="j"=>d.step(1),
            Key::Character(c) if !edit && c=="k"=>d.step(-1),
            Key::Character(c) if edit && self.mods.control_key() && c=="a"=>d.replace=true,
            Key::Character(c) if edit && self.mods.control_key() && c=="v"=>d.input(&clipboard_paste().unwrap_or_default()),
            Key::Named(NamedKey::Backspace) if edit=>{
                if d.replace{d.text.clear();d.replace=false;}else{d.text.pop();}
                if !d.items.is_empty(){d.message.clear();}
            }
            Key::Named(NamedKey::Space) if edit=>d.input(" "),
            Key::Character(c) if edit && !self.mods.control_key() && !self.mods.alt_key()=>d.input(c),
            _=>{}
        }
    }

    fn pick_sidebar_row(&mut self,path:&Path) {
        let e=&mut self.ui.explorer;
        let data=&self.ui.shell_sidebar;
        if !e.active {e.open(data,self.ui.sidebar_scroll);}
        if let Some(i)=e.rows.iter().position(|&i|data.entries[i].full_path==path){
            e.cursor=i;
            e.step(0,data);
        }
    }

    fn browse_directory(&mut self, path: PathBuf) {
        self.ui.explorer.browse(path, &self.ui.shell_sidebar.cwd);
        self.refresh_sidebar_if_needed(true);
    }

    fn select_file(&mut self, path: PathBuf, insert: bool) {
        self.ui.explorer.close();
        self.ui.explorer.selected = Some(path.clone());
        if self.ui.shell_sidebar.git.as_ref().and_then(|g| g.marks.get(&path)) == Some(&'D') {
            self.open_git();
            if let (Some(p), Some(g)) = (&mut self.ui.git_picker, &self.ui.shell_sidebar.git) {
                if let Some(i) = g.rows.iter().position(|r| g.root.join(&r.path) == path) {
                    p.selected = i;
                }
            }
            return;
        }
        if !insert {
            let tx = self.async_tx.clone();
            let wake = self.wake_cb.clone();
            std::thread::spawn(move || {
                if let Err(e) = super::explorer::open_default(&path) {
                    let _ = tx.send(AsyncResult::OpenError(format!("打开文件失败 · {e}")));
                    wake();
                }
            });
            return;
        }
        if !self.model_enabled(){
            clipboard_copy(path.to_string_lossy().into_owned());
            self.show_toast("路径已复制",0x58A6FF);
            return;
        }
        let ins = format!("{} ", shell_quote(&path.to_string_lossy()));
        let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
        self.ui.dock_text.insert_str(cur, &ins);
        self.ui.dock_cursor_byte = cur + ins.len();
        self.ui.focus_target = FocusTarget::CommandDock;
        self.refresh_live_route_hint();
    }

    fn explorer_key(&mut self, key: &Key, alt: bool, ctrl: bool, repeat: bool) -> bool {
        let ch = match key {
            Key::Character(c) => c.as_str(),
            _ => "",
        };
        if alt && ch.eq_ignore_ascii_case("e") {
            if repeat { return true; }
            if self.ui.explorer.active {
                self.ui.explorer.close();
            } else {
                self.ui.notices.open = false;
                self.ui.picker = None;
                self.ui.git_picker = None;
                self.ui.help_overlay_open = false;
                self.ui.agent_menu_open = false;
                self.ui.ime_preedit = None;
                self.ui.explorer.open(&self.ui.shell_sidebar, self.ui.sidebar_scroll);
            }
            return true;
        }
        if !self.ui.explorer.active { return false; }
        if alt && (matches!(key, Key::Named(NamedKey::Space)) || matches!(ch.to_ascii_lowercase().as_str(), "g" | "p" | "n" | "b" | " ")) {
            let overlay = self.ui.explorer_overlay();
            self.ui.explorer.close();
            if overlay && ch.eq_ignore_ascii_case("b") { return true; }
            return false;
        }
        let data = &self.ui.shell_sidebar;
        let e = &mut self.ui.explorer;
        let searching = e.query.is_some();
        let pending = e.directory.as_deref().is_some_and(|dir| dir != data.cwd);
        match key {
            Key::Named(NamedKey::Escape) if repeat=>{},
            Key::Named(NamedKey::Escape) if !e.marked.is_empty() => {
                e.marked.clear();e.space_down=false;
            }
            Key::Named(NamedKey::Escape) if searching => {
                e.query = None;
                e.refresh(data);
            }
            Key::Named(NamedKey::Escape) => e.close(),
            _ if pending => {}
            _ if !searching && (matches!(key,Key::Named(NamedKey::Space)) || ch==" ")=>{
                if !repeat {e.space();}
            }
            _ if !searching && e.space_down && matches!(ch,"j"|"k"|"h"|"l")=>{
                e.extend(if matches!(ch,"j"|"l"){1}else{-1},data);
            }
            _ if ctrl && ch=="a" && !repeat=>{
                e.marked=e.rows.iter().map(|i|data.entries[*i].full_path.clone()).collect();
                if searching && !e.marked.is_empty(){ e.query=None; e.refresh(data); }
            }
            _ if !searching && !repeat && ch=="i"=>self.file_action(file_ops::Kind::Info),
            _ if !searching && !repeat && (ch=="r" || matches!(key,Key::Named(NamedKey::F2)))=>self.file_action(file_ops::Kind::Rename),
            _ if !searching && !repeat && (ch=="d" || matches!(key,Key::Named(NamedKey::Delete)))=>self.file_action(file_ops::Kind::Trash),
            Key::Named(NamedKey::Tab) if !searching && !repeat=>{
                if let Some(row)=e.entry(data).filter(|r|r.is_dir){
                    e.toggle_branch(row.full_path.clone());
                    self.refresh_sidebar_if_needed(true);
                }
            }
            Key::Named(NamedKey::ArrowDown) => e.step(1, data),
            Key::Named(NamedKey::ArrowUp) => e.step(-1, data),
            Key::Named(NamedKey::Home) => e.step(isize::MIN, data),
            Key::Named(NamedKey::End) => e.step(isize::MAX, data),
            Key::Named(NamedKey::PageDown) => e.step(10, data),
            Key::Named(NamedKey::PageUp) => e.step(-10, data),
            _ if ctrl && ch.eq_ignore_ascii_case("n") => e.step(1, data),
            _ if ctrl && ch.eq_ignore_ascii_case("p") => e.step(-1, data),
            _ if !searching && ch == "j" => e.step(1, data),
            _ if !searching && ch == "k" => e.step(-1, data),
            _ if !searching && ch == "/" && e.marked.is_empty() => e.search("", data),
            _ if !searching && ch.eq_ignore_ascii_case("y") && !repeat => {
                let paths=e.targets(data);
                if !paths.is_empty(){
                    clipboard_copy(paths.iter().map(|p|p.to_string_lossy()).collect::<Vec<_>>().join("\n"));
                }
            }
            _ if !searching && !repeat && !ctrl && !alt && ch == "0" => {
                if e.return_to_origin(&data.cwd) {
                    self.refresh_sidebar_if_needed(true);
                }
            }
            _ if !searching && (ch == "h" || matches!(key, Key::Named(NamedKey::ArrowLeft | NamedKey::Backspace))) => {
                if let Some(parent) = Path::new(&data.cwd).parent() {
                    self.browse_directory(parent.to_owned());
                }
            }
            _ if !searching && !repeat && (ch=="L" || (ch=="l" && self.mods.shift_key()))=>{
                if let Some(row)=e.entry(data).filter(|r|r.is_dir) {
                    self.browse_directory(row.full_path.clone());
                }
            }
            _ if !searching && !repeat && (ch=="l" || matches!(key,Key::Named(NamedKey::ArrowRight)))=>{
                if e.expand_or_descend(data){self.refresh_sidebar_if_needed(true);}
            }
            Key::Named(NamedKey::Enter) if !repeat=>{
                if let Some(entry)=e.entry(data) {
                    let path=entry.full_path.clone();
                    if entry.is_dir {
                        if searching {e.query=None;e.refresh(data);}
                        e.toggle_branch(path);
                        self.refresh_sidebar_if_needed(true);
                    }else{
                        self.select_file(path,ctrl);
                    }
                }
            }
            Key::Named(NamedKey::Backspace) if searching => {
                if let Some(query) = e.query.as_mut() { query.pop(); }
                e.refresh(data);
            }
            Key::Named(NamedKey::Space) if searching => e.search(" ", data),
            Key::Character(c) if searching && !alt && !ctrl => e.search(c, data),
            _ => {}
        }
        true
    }

    fn open_git(&mut self) {
        self.ui.help_overlay_open = false;
        self.ui.agent_menu_open = false;
        self.ui.ime_preedit = None;
        self.ui.picker = None;
        let mut picker = git::Picker::default();
        picker.filter(self.ui.shell_sidebar.git.as_ref());
        self.ui.git_picker = Some(picker);
        self.refresh_sidebar_if_needed(true);
    }

    fn refresh_diff(&mut self) {
        let Some(p) = &mut self.ui.git_picker else { return };
        let target = p.target(self.ui.shell_sidebar.git.as_ref());
        if target != p.preview {
            p.preview = target.clone();
            p.scroll = 0;
            p.lines.clear();
            self.diff_dirty = true;
        }
        let Some(target) = target else { return };
        if self.diff_pending || !self.diff_dirty { return; }
        let Some(rt) = &self.rt else { return };
        self.diff_pending = true;
        self.diff_dirty = false;
        let tx = self.async_tx.clone();
        let wake = self.wake_cb.clone();
        rt.spawn_blocking(move || {
            let lines = git::diff(&target);
            let _ = tx.send(AsyncResult::Diff(target, lines));
            wake();
        });
    }

    fn toggle_stage(&mut self) {
        if self.ui.git_busy || self.registry.get(self.layout.focused)
            .is_none_or(|r| r.cwd != self.ui.shell_sidebar.cwd) { return; }
        let Some(p) = &mut self.ui.git_picker else { return };
        let Some(target) = p.target(self.ui.shell_sidebar.git.as_ref()) else { return };
        let Some(rt) = &self.rt else { return };
        p.error = None;
        self.stage_pending = true;
        self.ui.git_busy = true;
        let tx = self.async_tx.clone();
        let wake = self.wake_cb.clone();
        rt.spawn_blocking(move || {
            let result = git::toggle(&target);
            let _ = tx.send(AsyncResult::Stage(result));
            wake();
        });
    }

    fn git_key(&mut self, key: &Key, alt: bool, repeat: bool) -> bool {
        if alt && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("g")) {
            if !repeat && self.ui.git_picker.take().is_none() { self.open_git(); }
            return true;
        }
        let Some(p) = &mut self.ui.git_picker else { return false };
        let ctrl = self.mods.control_key();
        match key {
            Key::Named(NamedKey::Escape) if p.full => p.full = false,
            Key::Named(NamedKey::Escape) => self.ui.git_picker = None,
            Key::Named(NamedKey::Enter) if !repeat && !p.indices.is_empty() => p.full = !p.full,
            Key::Named(NamedKey::PageDown) => p.pan(16, self.ui.height, self.ui.git_busy),
            Key::Named(NamedKey::PageUp) => p.pan(-16, self.ui.height, self.ui.git_busy),
            Key::Named(NamedKey::ArrowUp) if p.full => p.pan(-1, self.ui.height, self.ui.git_busy),
            Key::Named(NamedKey::ArrowDown) if p.full => p.pan(1, self.ui.height, self.ui.git_busy),
            Key::Named(NamedKey::ArrowUp) => p.step(-1),
            Key::Named(NamedKey::ArrowDown) => p.step(1),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("n") => p.step(1),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("p") => p.step(-1),
            Key::Character(c) if p.full && c == "j" => p.pan(1, self.ui.height, self.ui.git_busy),
            Key::Character(c) if p.full && c == "k" => p.pan(-1, self.ui.height, self.ui.git_busy),
            _ if p.full => {}
            Key::Named(NamedKey::Space) if !repeat => self.toggle_stage(),
            Key::Character(c) if c == " " => { if !repeat { self.toggle_stage(); } }
            Key::Named(NamedKey::Backspace) => {
                p.query.pop();
                p.filter(self.ui.shell_sidebar.git.as_ref());
            }
            Key::Character(c) if !ctrl && !alt => {
                p.query.push_str(c);
                p.filter(self.ui.shell_sidebar.git.as_ref());
            }
            _ => {}
        }
        true
    }

    fn clarify_pane(&mut self, text: &str) {
        self.apply_view_op(UiOp::Picker);
        if let Some(picker) = &mut self.ui.picker {
            picker.narrow(text, &self.registry);
        }
    }

    fn picker_key(&mut self, key: &Key, alt: bool, repeat: bool) -> bool {
        if alt && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("p")) {
            if !repeat {
                self.ui.ime_preedit = None;
                if self.ui.picker.take().is_none() {
                    self.apply_view_op(UiOp::Picker);
                }
            }
            return true;
        }
        let Some(picker) = &mut self.ui.picker else { return false };
        match key {
            Key::Named(NamedKey::Escape) => self.ui.picker = None,
            Key::Named(NamedKey::Backspace) => picker.backspace(),
            Key::Named(NamedKey::ArrowUp) => picker.step(-1),
            Key::Named(NamedKey::ArrowDown) => picker.step(1),
            Key::Character(c) if c.eq_ignore_ascii_case("j") => picker.step(1),
            Key::Character(c) if c.eq_ignore_ascii_case("k") => picker.step(-1),
            _ if repeat => {}
            Key::Character(c) if c.len() == 1 && c.as_bytes()[0].is_ascii_digit() => {
                if let Some(id) = picker.digit(c.as_bytes()[0] as char) {
                    self.choose_pane(id);
                }
            }
            _ => {
                let Some(id) = picker.selected() else { return true };
                match key {
                    Key::Named(NamedKey::Enter) => self.choose_pane(id),
                    Key::Character(c) if c.eq_ignore_ascii_case("r") => self.edit_pane(id),
                    Key::Character(c) if c.eq_ignore_ascii_case("f") => self.fork_selected(id),
                    Key::Character(c) if c.eq_ignore_ascii_case("h") => {
                        self.ui.picker = None;
                        if let Err(e) = self.offer_handoff(id, None, "") {
                            self.show_toast(&e.to_string(), 0xDB6D28);
                        }
                    }
                    _ => {}
                }
            }
        }
        true
    }

    fn window_click(&mut self,event_loop:&ActiveEventLoop,pos:(f32,f32))->bool {
        let Some(w)=&self.window else{return false};
        let previous=self.title_click.take();
        if let Some((edge,_))=super::chrome::edge(&self.ui,pos){
            let _=w.drag_resize_window(edge);
            return true;
        }
        if pos.1>=TOP_BAR_H{return false;}
        if let Some(i)=super::chrome::button(&self.ui,pos){
            match i {
                0=>w.set_minimized(true),
                1=>w.set_maximized(!w.is_maximized()),
                _ if self.session_name.is_some()=>self.detach(),
                _=>event_loop.exit(),
            }
            return true;
        }
        if self.surface()!=Surface::Workspace || self.ui.menu_help.is_some() ||
            self.hits.iter().any(|h|super::cockpit::point_in_rect(Some(pos),h.rect)){return false;}
        if previous.is_some_and(|(at,p)|at.elapsed()<Duration::from_millis(410) && (p.0-pos.0).hypot(p.1-pos.1)<5.){
            w.set_maximized(!w.is_maximized());
        }else{
            self.title_click=Some((Instant::now(),pos));
            let _=w.drag_window();
        }
        true
    }

    fn handle_click(&mut self, pos: (f32, f32)) {
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|h| {
                pos.0 >= h.rect[0]
                    && pos.0 <= h.rect[0] + h.rect[2]
                    && pos.1 >= h.rect[1]
                    && pos.1 <= h.rect[1] + h.rect[3]
            })
            .map(|h| h.target.clone());

        if self.ui.explorer.dialog.is_some(){
            if let Some(HitTarget::FileConfirm(yes))=hit{self.confirm_file_action(yes);}
            return;
        }
        if let Some(menu)=self.ui.menu_help.take(){
            if menu==super::menu::Menu::Projects && self.ui.projects.selected.is_some() {
                if let Some(HitTarget::ProjectEdit(command))=hit {
                    let key=if command=="Enter"{Key::Named(NamedKey::Enter)}else{Key::Character(command.into())};
                    self.project_key(&key,false,false,false);
                }
            }
            return;
        }
        if matches!(hit,Some(HitTarget::MenuHelp)) {
            self.ui.menu_help = super::menu::Menu::current(&self.ui);
            return;
        }
        if self.ui.projects.editor.is_some(){return;}
        if self.manual_close_pending() {
            match hit {
                Some(HitTarget::BannerConfirm) => self.confirm_inline_banner(false),
                Some(HitTarget::BannerCancel) => self.cancel_dock_queue(),
                _ => {}
            }
            return;
        }
        if self.ui.runs.open {
            self.run_action(match hit { Some(HitTarget::Run(a)) => a, _ => runner::Action::Cancel });
            return;
        }
        if self.ui.settings.is_some() {
            if let Some(HitTarget::Setting(i)) = hit { self.adjust_settings(i); }
            return;
        }
        if self.ui.projects.selected.is_some() {
            match hit {
                Some(HitTarget::ProjectRow(i)) => self.choose_project(i),
                _ => self.ui.projects.selected = None,
            }
            return;
        }
        if self.ui.notices.open {
            match hit {
                Some(HitTarget::NoticeJump(id)) => self.jump_notice(id),
                Some(HitTarget::NoticeMute) => self.ui.notices.muted = !self.ui.notices.muted,
                Some(HitTarget::NoticeArea) => {}
                _ => self.ui.notices.open = false,
            }
            return;
        }
        if let Some(p) = &mut self.ui.git_picker {
            match hit {
                Some(HitTarget::GitRow(i)) if i < p.indices.len() => p.selected = i,
                Some(HitTarget::GitDiff | HitTarget::GitArea) => {}
                _ => self.ui.git_picker = None,
            }
            return;
        }
        if let Some(picker) = self.ui.picker.take() {
            if let Some(HitTarget::PickerRow(id)) = hit {
                if picker.contains(id) { self.choose_pane(id); }
            }
            return;
        }
        if self.ui.explorer.active && !matches!(&hit, Some(HitTarget::SidebarDirOpen(_)
            | HitTarget::SidebarFileSelect(_) | HitTarget::SidebarRefresh | HitTarget::SidebarArea)) {
            let overlay = self.ui.explorer_overlay();
            self.ui.explorer.close();
            if overlay { return; }
        }
        let Some(target) = hit else {
            self.ui.agent_menu_open = false;
            self.ui.help_overlay_open = false;
            self.ui.selection = None;
            return;
        };

        // A second click can arrive before the closed launcher is redrawn.
        if !self.ui.agent_menu_open && matches!(target,
            HitTarget::AgentPlacementMode(_) | HitTarget::SpawnAgent(_)) {
            return;
        }
        if self.ui.agent_menu_open && !matches!(target, HitTarget::AgentMenuOverlay
            | HitTarget::AgentPlacementMode(_) | HitTarget::SpawnAgent(_)) {
            self.ui.agent_menu_open = false;
            return;
        }
        if !matches!(target, HitTarget::HelpToggle | HitTarget::HelpOverlay) {
            self.ui.help_overlay_open = false;
        }
        if !matches!(target, HitTarget::PaneBody(_)) {
            self.ui.selection = None;
        }

        // Hit regions come from the last frame. A PTY can exit or the project
        // can switch before its queued mouse event is handled.
        if let HitTarget::PaneHeader(id) | HitTarget::PaneBody(id) | HitTarget::PaneList(id)
            | HitTarget::TopPanePill(id) | HitTarget::StackTab(id) | HitTarget::PaneZoom(id)
            | HitTarget::PaneSplitRight(id) | HitTarget::PaneClose(id) = &target
        {
            if !self.layout.contains(*id) || !self.panes.contains_key(id) { return; }
        }

        match target {
            HitTarget::Run(a) => self.run_action(a),
            HitTarget::Settings => self.open_settings(),
            HitTarget::Setting(_) | HitTarget::MenuHelp => {}
            HitTarget::Projects => self.project_menu(),
            HitTarget::ProjectRow(_) | HitTarget::ProjectEdit(_) => {}
            HitTarget::NoticeToggle => self.ui.notices.toggle(),
            HitTarget::NoticeJump(id) => self.jump_notice(id),
            HitTarget::NoticeArea | HitTarget::NoticeMute => {}
            HitTarget::GitOpen => self.open_git(),
            HitTarget::GitRow(_) | HitTarget::GitArea | HitTarget::GitDiff | HitTarget::PickerRow(_) => {}
            HitTarget::PaneHeader(id) => {
                self.choose_pane(id);
                self.reorder = Reorder::begin(&self.layout, id, pos);
                self.update_hover_cursor(pos);
            }
            HitTarget::PaneList(id) => {
                self.ui.ime_preedit = None;
                self.ui.picker = Some(super::picker::Picker::new(&self.layout, id));
            }
            HitTarget::TopPanePill(id) | HitTarget::StackTab(id) => {
                self.choose_pane(id);
            }
            HitTarget::PaneZoom(id) => {
                let op = if self.layout.zoomed == Some(id) {
                    UiOp::Unzoom
                } else {
                    UiOp::Zoom
                };
                let before = self.layout.clone();
                if self.layout.apply_ui(id, op, None, None, None, None).is_ok() {
                    self.layout.commit_layout(&before, "最大化切换");
                    self.activate_terminal();
                }
            }
            HitTarget::PaneSplitRight(id) => self.split_shell_at(id, Some(Dir::Right)),
            HitTarget::PaneClose(id) => {
                self.request_close_pane(id);
            }
            HitTarget::PaneBody(id) => {
                self.choose_pane(id);
                if let Some((row, col)) = self.hit_cell_at(id, pos) {
                    self.ui.selection = Some(PaneSelection {
                        pane: id,
                        start: (row, col),
                        end: (row, col),
                    });
                    self.selecting_pane = Some(id);
                } else {
                    self.ui.selection = None;
                }
            }
            HitTarget::ScrollToBottom(id) => {
                if let Some(rt) = self.panes.get_mut(&id) {
                    rt.vt.scroll_to_bottom();
                }
            }
            HitTarget::HelpToggle => {
                self.ui.help_overlay_open = !self.ui.help_overlay_open;
            }
            HitTarget::HelpOverlay
            | HitTarget::AgentMenuOverlay
            | HitTarget::FileConfirm(_) | HitTarget::SidebarArea => {}
            HitTarget::SidebarToggle => {
                self.ui.sidebar_expanded = !self.ui.sidebar_expanded;
            }
            HitTarget::SidebarRefresh => {
                self.refresh_sidebar_if_needed(true);
                let is_agent = self
                    .registry
                    .get(self.layout.focused)
                    .map(|r| r.agent.is_agent())
                    .unwrap_or(false);
                if is_agent {
                    self.telemetry.trigger_refresh(true);
                    self.show_toast("正在刷新目录与当前 Agent 额度", 0x34D399);
                } else {
                    self.show_toast("正在刷新目录与磁盘空间", 0x6B95F6);
                }
            }
            HitTarget::SidebarDirOpen(path) | HitTarget::SidebarFileSelect(path) if self.mods.shift_key() => {
                if self.ui.shell_sidebar.entries.iter().any(|e|e.full_path==path) {
                    self.pick_sidebar_row(&path);
                    self.ui.explorer.toggle_mark(path);
                }
            }
            HitTarget::SidebarDirOpen(path) => {
                if self.sidebar_cwd()!=self.ui.shell_sidebar.cwd {return;}
                self.pick_sidebar_row(&path);
                if Path::new(&self.ui.shell_sidebar.cwd).parent()==Some(path.as_path()){
                    self.browse_directory(path);
                } else {
                    self.ui.explorer.toggle_branch(path);
                    self.refresh_sidebar_if_needed(true);
                }
            }
            HitTarget::SidebarFileSelect(path) => self.select_file(path, self.mods.control_key()),
            HitTarget::DockArea => {
                self.ui.focus_target = FocusTarget::CommandDock;
            }
            HitTarget::ModePill => {
                self.ui.focus_target = FocusTarget::CommandDock;
                self.ui.input_mode = self.ui.input_mode.cycle();
                self.refresh_live_route_hint();
            }
            HitTarget::AgentMenuBtn => self.toggle_launcher(),
            HitTarget::ShortcutLock => self.toggle_shortcut_lock(),
            HitTarget::LayoutHistory { redo } => self.navigate_layout(redo),
            HitTarget::AgentPlacementMode(mode) => self.ui.agent_placement = mode,
            HitTarget::SpawnAgent(ag) => self.launch_selected(ag),
            HitTarget::BannerConfirm => self.confirm_inline_banner(false),
            HitTarget::BannerSecondary => self.confirm_inline_banner(true),
            HitTarget::BannerCancel => self.cancel_dock_queue(),
            HitTarget::FixCandidate(idx) => {
                if let Some(InlineBanner::PendingFix { candidates, .. }) = &self.ui.inline_banner {
                    if let Some(c) = candidates.get(idx).cloned() {
                        self.ui.dock_text = c;
                        self.ui.dock_cursor_byte = self.ui.dock_text.len();
                        self.ui.inline_banner = None;
                        self.ui.focus_target = FocusTarget::CommandDock;
                        self.refresh_live_route_hint();
                    }
                }
            }
            HitTarget::Divider {
                path,
                axis,
                split_rect,
            } => {
                self.ui.dragging_divider = true;
                self.drag = Some(DragState {
                    before: self.layout.clone(),
                    path,
                    axis,
                    split_rect,
                });
            }
        }
    }

    fn input_target(&self) -> Option<(Surface, FocusTarget)> {
        if self.ui.menu_help.is_some() || !self.ui.window_focused || self.manual_close_pending() { return None; }
        let surface = self.surface();
        match surface {
            Surface::Workspace => Some((surface, self.ui.focus_target)),
            Surface::Editor => Some((surface, FocusTarget::CommandDock)),
            Surface::Git if self.ui.git_picker.as_ref().is_some_and(|p| !p.full) =>
                Some((surface, FocusTarget::CommandDock)),
            Surface::Explorer if self.ui.explorer.query.is_some() || self.ui.explorer.dialog.as_ref().is_some_and(|d|d.kind==file_ops::Kind::Rename) =>
                Some((surface, FocusTarget::CommandDock)),
            _ => None,
        }
    }

    fn sync_ime(&mut self) {
        let target = self.input_target();
        if target == self.ime_target { return; }
        let composing = self.ui.ime_preedit.take().is_some();
        if let Some(win) = &self.window {
            if self.ime_target.is_some() && (target.is_none() || composing) {
                win.set_ime_allowed(false);
            }
            if target.is_some() && (self.ime_target.is_none() || composing) {
                win.set_ime_allowed(true);
            }
        }
        self.ime_target = target;
    }

    fn redraw(&mut self) {
        self.sync_ime();
        if self.ui.window_focused && !self.ui.notices.open && self.ui.git_picker.is_none() && self.ui.picker.is_none() {
            self.ui.notices.read(self.layout.focused);
        }
        self.ui.queued_inputs = self.dock_queue.len();
        self.refresh_sidebar_if_needed(false);
        self.refresh_diff();
        self.advance_ui_animations();
        let Some(window) = self.window.clone() else { return };
        self.ui.window_maximized=window.is_maximized();
        let scope = (self.layout.pane_count()!=self.panes.len()).then(||self.scoped_registry());
        let Some(renderer) = self.renderer.as_mut() else { return };

        let visible = self.layout.snapshot().visible_panes;
        let grids = &mut self.grids;
        grids.retain(|id, _| visible.iter().any(|(pid, _)| pid == id));
        for (pid, _) in visible {
            if let Some(rt) = self.panes.get_mut(&pid) {
                rt.vt.refresh_grid(grids.entry(pid).or_default());
            }
        }
        let now_ms = now_unix_ms();
        self.ui.starting.retain(|id, start| {
            now_ms.saturating_sub(*start) < 3000 && grids.get(id).is_none_or(|grid| {
                !grid.cells.iter().any(|cell| !cell.ch.is_whitespace())
            })
        });
        self.ui.anim_phase = self.start_time.elapsed().as_secs_f32();

        let mut out = render_cockpit(
            &mut self.atlas,
            &self.layout,
            scope.as_ref().unwrap_or(&self.registry),
            grids,
            &self.telemetry_snap,
            &self.ui,
            now_ms,
        );
        if self.quit_armed.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            let layer = out.draw_list.add_layer(None);
            let w = (self.ui.width - 20.).min(420.);
            let x = (self.ui.width - w) * 0.5;
            layer.push_rounded_rect(x, 10., w, 42., 8., crate::render::theme::rgba_hex(0x512329, 1.), 0., [0.;4]);
            layer.push_text(&mut self.atlas, "再次按 Ctrl+Shift+Q 结束会话及所有任务，其他键取消",
                x+14., 23., 12., 0xFFE6DF, 1., false, true, Some(w-28.));
        }
        self.hits = out.hits;
        self.pane_body_rects = out.pane_body_rects;
        for (pid, cols, rows) in out.pane_grid_sizes {
            let changed = self
                .last_pane_sizes
                .iter()
                .find(|(id, _, _)| *id == pid)
                .map(|(_, c, r)| *c != cols || *r != rows)
                .unwrap_or(true);
            if changed {
                if let Some(rt) = self.panes.get_mut(&pid) {
                    rt.vt.resize(cols, rows);
                    rt.pty.resize(cols, rows);
                }
            }
            if let Some(entry) = self.last_pane_sizes.iter_mut().find(|(id, _, _)| *id == pid) {
                entry.1 = cols;
                entry.2 = rows;
            } else {
                self.last_pane_sizes.push((pid, cols, rows));
            }
        }

        if self.ime_target.is_some() {
            window.set_ime_cursor_area(
                LogicalPosition::new(out.ime_cursor_rect[0], out.ime_cursor_rect[1]),
                LogicalSize::new(out.ime_cursor_rect[2], out.ime_cursor_rect[3]),
            );
        }

        let clear = crate::render::theme::rgba_hex(crate::render::theme::BG_L0, 1.0);
        if let Err(e) = renderer.render(
            &mut self.atlas,
            &out.draw_list,
            [clear[0] as f64, clear[1] as f64, clear[2] as f64],
        ) {
            tracing::warn!("GPU 渲染帧错误: {e}");
        }
        if let Some(tx)=self.start_model.take() {let _=tx.send(());}
    }
    fn detach(&mut self) {
        self.finish_resize(false);
        self.save_projects();
        self.reorder = None;
        self.ui.window_focused = false;
        self.ui.hover_pos = None;
        self.ui.ime_preedit = None;
        self.ui.dragging_divider = false;
        self.mods = ModifiersState::empty();
        self.drag = None;
        self.selecting_pane = None;
        self.quit_armed = None;
        self.renderer = None;
        self.window = None;
        self.atlas.release_cache();
        self.grids.clear();
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if let Some(rt) = &self.rt {
            // Return free renderer allocations without blocking the event loop.
            // SAFETY: glibc synchronizes heap arenas, no pointers are passed.
            rt.spawn_blocking(|| unsafe { libc::malloc_trim(0); });
        }
        self.hits.clear();
        self.ui.motion.reset_workspace();
    }

    fn attach(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        if let Some(win) = &self.window {
            win.set_minimized(false);
            win.focus_window();
            win.request_redraw();
            return Ok(());
        }
        let mut title = "nlsh-gui — Multi-Agent Terminal Cockpit".to_string();
        if let Some(name) = &self.session_name {
            title.push_str(&format!("  ·  {name}"));
        }
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_decorations(false)
            .with_min_inner_size(LogicalSize::new(360.,260.))
            .with_maximized(self.memory.maximized())
            .with_inner_size(self.memory.initial_size(&self.ui));
        let win = Arc::new(event_loop.create_window(attrs)?);
        let renderer = WgpuRenderer::new(Arc::clone(&win))?;
        self.ui.window_focused = win.has_focus();
        self.ime_target = None;
        let sf = (win.scale_factor() as f32).clamp(1.0, 4.0);
        let sz = win.inner_size();
        self.ui.scale_factor = sf;
        self.ui.width = sz.width as f32 / sf;
        self.ui.height = sz.height as f32 / sf;
        self.ui.sync_sidebar_width();
        self.memory.window_resized();
        self.atlas.set_scale_factor(sf);
        // 新渲染器的纹理为空，即使缩放比例没变也要重新上传字形。
        self.atlas.dirty = true;
        self.window = Some(win.clone());
        self.renderer = Some(renderer);
        self.last_anim_tick = Instant::now();
        self.refresh_sidebar_if_needed(true);
        if let Some(ms) = self.auto_exit_ms.take() {
            let p = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                let _ = p.send_event(UserEvent::Quit);
            });
        }
        win.request_redraw();
        Ok(())
    }

    fn session_request(&mut self, event_loop: &ActiveEventLoop, action: Action) -> Result<String> {
        match action {
            Action::Attach => self.attach(event_loop)?,
            Action::Detach if self.window.is_some() => self.detach(),
            Action::Quit => {
                event_loop.exit();
                return Ok("正在结束会话".into());
            }
            _ => {}
        }
        let state = if self.window.is_some() { "窗口已打开" } else { "后台运行" };
        Ok(format!("{state}  PID {}  {} 个面板", std::process::id(), self.panes.len()))
    }
}

impl ApplicationHandler<UserEvent> for CockpitApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.started {
            self.started = true;
            self.attach(event_loop).expect("创建 Wayland/X11 窗口失败");
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() { self.refresh_sidebar_if_needed(false); }
        // 静止窗口也需要触发空闲摘要、遥测与过期提示。
        if self.last_probe.elapsed() >= Duration::from_millis(500) && self.drain_pty_and_events() {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        if self.panes.len() == 1 && self.registry.get(self.layout.focused)
            .is_some_and(|rec| matches!(rec.activity, AgentActivity::Exited(_))) {
            event_loop.exit();
            return;
        }
        self.sync_ime();
        let probe = self.last_probe + Duration::from_millis(500);
        let mut next = self.tick_hints().map_or(probe, |due| due.min(probe));
        if let (Some(w),Some(hint))=(&self.window,&self.ui.dock_result){
            let now=Instant::now();
            if hint.until<=now {self.ui.dock_result=None;w.request_redraw();}
            else if self.ui.motion.enabled && hint.until-now<=Duration::from_millis(200){
                let due=self.last_anim_tick+Duration::from_millis(25);
                if due<=now{w.request_redraw();}else{next=next.min(due);}
            }else{
                next=next.min(if self.ui.motion.enabled{hint.until-Duration::from_millis(200)}else{hint.until});
            }
        }
        if self.window.is_some() && (!self.ui.starting.is_empty() || (self.ui.inferring && self.ui.motion.enabled)) {
            // Drive the small loading pulse at low frequency even with layout motion disabled.
            let due = self.last_anim_tick + Duration::from_millis(50);
            if due <= Instant::now() {
                if let Some(w) = &self.window { w.request_redraw(); }
            } else {
                next = next.min(due);
            }
        }
        let hovered = if self.ui.window_focused && self.surface() == Surface::Workspace
            && self.drag.is_none() && self.reorder.is_none() {
            self.hits.iter().find_map(|h| match h.target {
                HitTarget::LayoutHistory { redo }
                    if super::cockpit::point_in_rect(self.ui.hover_pos, h.rect) => Some(redo),
                _ => None,
            })
        } else { None };
        let (changed, due) = self.ui.history_hover.tick(hovered, Instant::now());
        if let Some(at) = due { next = next.min(at); }
        if changed {
            if let Some(w) = &self.window { w.request_redraw(); }
        }
        event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(next));
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Quit => event_loop.exit(),
            UserEvent::Agent(raw, sent, reply) => {
                self.drain_pty_and_events();
                let result = self.agent_response(&raw, sent);
                let _ = reply.send(result.to_string());
                if let Some(w) = &self.window { w.request_redraw(); }
            }
            UserEvent::Session(action, reply) => {
                let result = match self.session_request(event_loop, action) {
                    Ok(text) => format!("OK {text}"),
                    Err(e) => format!("ERR {e}"),
                };
                let _ = reply.send(result);
            }
            UserEvent::Notice(id) => {
                if self.panes.contains_key(&id) {
                    if let Err(e) = self.attach(event_loop) {
                        tracing::warn!("恢复通知窗口失败 {e}");
                        return;
                    }
                    self.jump_notice(id);
                }
            }
            UserEvent::Wake => {
                if self.drain_pty_and_events() {
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.window.as_ref().is_none_or(|w| w.id() != window_id) { return; }
        match event {
            WindowEvent::CloseRequested if self.session_name.is_some() => self.detach(),
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(focused) => {
                self.ui.window_focused = focused;
                self.sync_ime();
                if !focused { self.ui.explorer.space_down=false;self.finish_resize(false); self.ui.ime_preedit = None; self.mods = ModifiersState::empty(); self.quit_armed = None; self.reorder = None; }
                if let Some(w) = &self.window { w.request_redraw(); }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.memory.window_resized();
                let sf = (scale_factor as f32).clamp(1.0, 4.0);
                self.ui.scale_factor = sf;
                self.atlas.set_scale_factor(sf);
                if let Some(w) = &self.window {
                    let sz = w.inner_size();
                    self.ui.width = sz.width as f32 / sf;
                    self.ui.height = sz.height as f32 / sf;
                    if let Some(r) = self.renderer.as_mut() {
                        r.resize(sz.width, sz.height, sf);
                    }
                    w.request_redraw();
                }
            }
            WindowEvent::Resized(new_size) => {
                self.memory.window_resized();
                self.finish_resize(false);
                self.reorder = None;
                let sf = self
                    .window
                    .as_ref()
                    .map(|w| (w.scale_factor() as f32).clamp(1.0, 4.0))
                    .unwrap_or(self.ui.scale_factor);
                self.ui.scale_factor = sf;
                self.ui.width = new_size.width as f32 / sf;
                self.ui.height = new_size.height as f32 / sf;
                self.atlas.set_scale_factor(sf);
                if let Some(r) = self.renderer.as_mut() {
                    r.resize(new_size.width, new_size.height, sf);
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
            }
            WindowEvent::CursorLeft { .. } => {
                self.ui.hover_pos = None;
                if let Some(w) = &self.window { w.request_redraw(); }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let sf = self.ui.scale_factor.max(1.0);
                let pos = (position.x as f32 / sf, position.y as f32 / sf);
                self.ui.hover_pos = Some(pos);
                if let (Some(r), Some(ws)) = (&mut self.reorder, self.ui.motion.last_workspace) {
                    r.update_drag(pos, ws, self.mods.shift_key());
                }
                if let Some(d) = &self.drag {
                    let ratio = match d.axis {
                        Axis::Vertical => (pos.0 - d.split_rect[0]) / d.split_rect[2].max(1.0),
                        Axis::Horizontal => (pos.1 - d.split_rect[1]) / d.split_rect[3].max(1.0),
                    };
                    self.layout.set_split_ratio(&d.path, ratio);
                }
                if let Some(sel_pane) = self.selecting_pane {
                    if let Some((row, col)) = self.hit_cell_at(sel_pane, pos) {
                        if let Some(sel) = self.ui.selection.as_mut() {
                            sel.end = (row, col);
                        }
                    }
                }
                self.update_hover_cursor(pos);
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Left {
                    if state == ElementState::Pressed {
                        if let Some(pos) = self.ui.hover_pos {
                            if self.window_click(event_loop,pos){return;}
                            self.handle_click(pos);
                        }
                    } else {
                        if let Some(r) = self.reorder.take() {
                            if let (Some(pos), Some(ws)) = (self.ui.hover_pos, self.ui.motion.last_workspace) {
                                if super::cockpit::point_in_rect(Some(pos), ws) {
                                    r.commit(&mut self.layout);
                                }
                            }
                        }
                        self.finish_resize(false);
                        self.selecting_pane = None;
                        if let Some(pos) = self.ui.hover_pos {
                            self.update_hover_cursor(pos);
                        }
                    }
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::MouseWheel { .. } | WindowEvent::Ime(_) if self.ui.menu_help.is_some() => {}
            WindowEvent::Ime(_) if self.ui.agent_menu_open => {}
            WindowEvent::MouseWheel { delta, .. } if self.ui.runs.open => {
                let d = match delta { MouseScrollDelta::LineDelta(_,y) => y, MouseScrollDelta::PixelDelta(p) => p.y as f32 };
                self.run_action(runner::Action::Move(if d>0. {-1} else {1}));
                if let Some(w)=&self.window { w.request_redraw(); }
            }
            WindowEvent::MouseWheel { .. } | WindowEvent::Ime(_) if self.ui.settings.is_some() || self.ui.runs.open => {}
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y.round() as i32 * 3,
                    MouseScrollDelta::PixelDelta(p) => {
                        ((p.y as f32) / (14.0 * self.ui.scale_factor.max(1.0))).round() as i32
                    }
                };
                if let Some(d)=&mut self.ui.explorer.dialog{
                    d.step(-lines.signum() as isize);
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.ui.projects.editor.is_none() && lines!=0 && self.ui.projects.selected.is_some(){
                    self.project_key(&Key::Named(if lines>0{NamedKey::ArrowUp}else{NamedKey::ArrowDown}),false,false,false);
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.ui.projects.editor.is_some(){return;}
                if self.ui.agent_menu_open {
                    self.launcher_step(-lines.signum() as isize);
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if self.ui.notices.open {
                    self.ui.notices.step(-lines.signum() as isize);
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if let Some(p) = &mut self.ui.git_picker {
                    let preview = self.ui.hover_pos.is_some_and(|pos| self.hits.iter().any(|h|
                        matches!(h.target, HitTarget::GitDiff) && super::cockpit::point_in_rect(Some(pos), h.rect)));
                    if preview || p.full { p.pan(-lines, self.ui.height, self.ui.git_busy); } else { p.step(-lines.signum()); }
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if let Some(picker) = &mut self.ui.picker {
                    if lines != 0 {
                        picker.step(-lines.signum());
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                    return;
                }
                if self.ui.explorer.active {
                    self.ui.explorer.step(-lines.signum() as isize, &self.ui.shell_sidebar);
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                let over_sidebar = self
                    .ui
                    .hover_pos
                    .and_then(|pos| {
                        self.hits.iter().rev().find(|h| {
                            pos.0 >= h.rect[0]
                                && pos.0 <= h.rect[0] + h.rect[2]
                                && pos.1 >= h.rect[1]
                                && pos.1 <= h.rect[1] + h.rect[3]
                        })
                    })
                    .map(|h| {
                        matches!(
                            h.target,
                            HitTarget::SidebarArea
                                | HitTarget::SidebarDirOpen(_)
                                | HitTarget::SidebarFileSelect(_)
                        )
                    })
                    .unwrap_or(false);
                if over_sidebar {
                    let step_delta = if lines > 0 {
                        -(lines / 3).max(1) as isize
                    } else if lines < 0 {
                        ((-lines) / 3).max(1) as isize
                    } else {
                        0
                    };
                    let max_idx = self.ui.shell_sidebar.entries.len().saturating_sub(1);
                    let next = (self.ui.sidebar_scroll as isize + step_delta)
                        .clamp(0, max_idx as isize) as usize;
                    self.ui.sidebar_scroll = next;
                    let newly_loaded = self.ui.shell_sidebar.ensure_lazy_window(next, 24);
                    if !newly_loaded.is_empty() {
                        self.ui.motion.mark_lazy_loaded(&newly_loaded);
                    }
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                    return;
                }
                let target_pid = self
                    .ui
                    .hover_pos
                    .and_then(|pos| self.pane_at_pos(pos))
                    .unwrap_or(self.layout.focused);
                if let Some(rt) = self.panes.get_mut(&target_pid) {
                    rt.vt.scroll_lines(lines);
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::Ime(_) if self.ime_target.is_none() || self.ime_target != self.input_target() => {}
            WindowEvent::Ime(_) if self.ui.help_overlay_open
                || self.ui.agent_menu_open || self.ui.settings.is_some() => {}
            WindowEvent::Ime(ime) if self.ui.projects.editor.is_some() => {
                match ime {
                    Ime::Commit(s)=>{self.ui.ime_preedit=None; self.ui.projects.editor.as_mut().unwrap().input(&s);}
                    Ime::Preedit(s,cur)=>self.ui.ime_preedit=(!s.is_empty()).then_some((s,cur)),
                    _=>{}
                }
                if let Some(w)=&self.window{w.request_redraw();}
            }
            WindowEvent::Ime(_) if self.ui.projects.selected.is_some()=>{}
            WindowEvent::Ime(ime) if self.ui.explorer.active => {
                if let Some(d)=&mut self.ui.explorer.dialog{
                    match ime{
                        Ime::Commit(text)=>{d.input(&text);self.ui.ime_preedit=None;}
                        Ime::Preedit(text,cur)=>self.ui.ime_preedit=(!text.is_empty()).then_some((text,cur)),
                        _=>{}
                    }
                    if let Some(w)=&self.window{w.request_redraw();}
                }else if let Ime::Commit(text) = ime {
                    if self.ui.explorer.query.is_some() {
                        self.ui.explorer.search(&text, &self.ui.shell_sidebar);
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                }
            }
            WindowEvent::Ime(_) if self.ui.notices.open => {}
            WindowEvent::Ime(ime) if self.ui.git_picker.is_some() => {
                if let (Ime::Commit(text), Some(p)) = (ime, &mut self.ui.git_picker) {
                    if !p.full {
                        p.query.push_str(&text);
                        p.filter(self.ui.shell_sidebar.git.as_ref());
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                }
            }
            WindowEvent::Ime(_) if self.ui.picker.is_some() => {}
            WindowEvent::Ime(ime) => {
                match ime {
                    Ime::Enabled => {}
                    Ime::Preedit(s, cur) => {
                        self.ui.ime_preedit = (!s.is_empty()).then_some((s, cur));
                    }
                    Ime::Commit(text) => {
                        self.ui.ime_preedit = None;
                        match self.ui.focus_target {
                            FocusTarget::CommandDock => {
                                let idx = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                self.ui.dock_text.insert_str(idx, &text);
                                self.ui.dock_cursor_byte = idx + text.len();
                                self.refresh_live_route_hint();
                            }
                            FocusTarget::PaneTerminal(pid) => {
                                if let Some(rt) = self.panes.get_mut(&pid) {
                                    rt.vt.scroll_to_bottom();
                                    rt.pty.write_bytes(text.as_bytes());
                                }
                            }
                        }
                    }
                    Ime::Disabled => {
                        self.ui.ime_preedit = None;
                    }
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { is_synthetic: true, .. } => {}
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    if matches!(event.logical_key,Key::Named(NamedKey::Space)) || matches!(&event.logical_key,Key::Character(c) if c==" "){
                        self.ui.explorer.space_down=false;
                    }
                    return;
                }
                if self.ui.explorer.dialog.is_some(){
                    self.file_dialog_key(&event.logical_key,event.repeat);
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.drag.is_some() {
                    if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                        self.finish_resize(true);
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                    return;
                }
                // Only an explicitly requested manual close owns terminal Enter.
                // A late inference response must never intercept terminal typing.
                if self.manual_close_pending() {
                    if !event.repeat && self.mods.is_empty() {
                        match event.logical_key {
                            Key::Named(NamedKey::Enter) => self.confirm_inline_banner(false),
                            Key::Named(NamedKey::Escape) => self.cancel_dock_queue(),
                            _ => {}
                        }
                    }
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if self.reorder.is_some() && matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                    self.reorder = None;
                    if let Some(pos) = self.ui.hover_pos { self.update_hover_cursor(pos); }
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                let alt = self.mods.alt_key();
                let ctrl = self.mods.control_key();
                let shift = self.mods.shift_key();
                let key = &event.logical_key;
                let surface = self.surface();
                let quit = self.mods == (ModifiersState::CONTROL | ModifiersState::SHIFT)
                    && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("q"));
                if !quit && !matches!(key, Key::Named(NamedKey::Control | NamedKey::Shift)) {
                    self.quit_armed = None;
                }
                if let Some(menu)=super::menu::Menu::current(&self.ui) {
                    let toggle=menu.help_key(&self.ui,key,self.mods);
                    let open=self.ui.menu_help==Some(menu);
                    if toggle || open {
                        if event.repeat {return;}
                        let dismiss=toggle || matches!(key, Key::Named(NamedKey::Escape));
                        if !dismiss && !menu.help_action(&self.ui,&self.layout,key,self.mods) {return;}
                        self.ui.menu_help=if open {None}else{Some(menu)};
                        if let Some(w)=&self.window {w.request_redraw();}
                        if dismiss {return;}
                    }
                }
                if self.ui.runs.open {
                    self.run_key(key, event.repeat);
                    if let Some(w)=&self.window { w.request_redraw(); }
                    return;
                }
                if surface == Surface::Help {
                    if !event.repeat && (shortcuts::help(key, self.mods) || matches!(key, Key::Named(NamedKey::Escape))) {
                        self.ui.help_overlay_open = false;
                        if let Some(w) = &self.window { w.request_redraw(); }
                    }
                    return;
                }
                if !shortcuts::accepts(surface, key, self.mods) {
                    if surface == Surface::Workspace {
                        if let FocusTarget::PaneTerminal(id) = self.ui.focus_target {
                            self.forward_terminal_key(id, &event);
                        }
                    }
                    return;
                }
                if self.ui.settings.is_some() {
                    self.settings_key(&event.logical_key, event.repeat);
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }

                if self.ui.projects.editor.is_some() {
                    self.editor_key(&event.logical_key,ctrl,event.repeat);
                    if self.ui.projects.editor.is_none(){self.ui.ime_preedit=None;}
                    if let Some(w)=&self.window{w.request_redraw();}
                    return;
                }
                if self.handle_launcher_shortcuts(&event) {
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                if surface == Surface::Workspace && alt && !ctrl && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("r")) {
                    if !event.repeat { self.run_action(if shift {runner::Action::Start} else {runner::Action::Open}); }
                    if let Some(w)=&self.window { w.request_redraw(); }
                    return;
                }
                if alt && shift && self.session_name.is_some()
                    && matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("d")) {
                    self.detach();
                    return;
                }
                if quit {
                    if !event.repeat {
                        if self.quit_armed.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
                            event_loop.exit();
                        } else {
                            self.quit_armed = Some(Instant::now());
                            if let Some(w) = &self.window { w.request_redraw(); }
                        }
                    }
                    return;
                }
                if self.project_key(&event.logical_key, alt, shift, event.repeat) || self.explorer_key(&event.logical_key, alt, ctrl, event.repeat) || self.notice_key(&event.logical_key, alt, shift, event.repeat) || self.git_key(&event.logical_key, alt, event.repeat) || self.picker_key(&event.logical_key, alt, event.repeat) {
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }

                // F1 快捷帮助
                if shortcuts::help(key, self.mods) {
                    if event.repeat { return; }
                    self.ui.help_overlay_open = !self.ui.help_overlay_open;
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }

                // 终端字号缩放 Ctrl+= / Ctrl+- / Ctrl+0
                if ctrl && !alt {
                    if let Key::Character(c) = &event.logical_key {
                        if c == "=" || c == "+" {
                            self.scale_terminal_font(1.0);
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        if c == "-" {
                            self.scale_terminal_font(-1.0);
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        if c == "0" && !shift {
                            self.reset_terminal_font();
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                    }
                }

                if matches!(self.ui.focus_target,FocusTarget::PaneTerminal(_)) {
                    if self.mods.is_empty() && matches!(event.logical_key,Key::Named(NamedKey::F2)) {
                        if !event.repeat {self.edit_pane(self.layout.focused);}
                        if let Some(w)=&self.window{w.request_redraw();}
                        return;
                    }
                    if alt && shift && matches!(&event.logical_key,Key::Character(c) if c.eq_ignore_ascii_case("f")){
                        if !event.repeat {self.fork_selected(self.layout.focused);}
                        if let Some(w)=&self.window{w.request_redraw();}
                        return;
                    }
                }
                if self.mods == ModifiersState::CONTROL && matches!(&event.logical_key, Key::Character(c) if c == ",") {
                    if !event.repeat { self.open_settings(); }
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
                // 全局 Alt 快捷键
                if alt {
                    match &event.logical_key {
                        Key::Named(NamedKey::Space) => {
                            if event.repeat { return; }
                            if !self.model_enabled() {
                                self.open_settings();
                                if let Some(e)=&mut self.ui.settings{e.row=5;}
                                if let Some(w)=&self.window{w.request_redraw();}
                                return;
                            }
                            self.ui.focus_target = match self.ui.focus_target {
                                FocusTarget::CommandDock => FocusTarget::PaneTerminal(self.layout.focused),
                                FocusTarget::PaneTerminal(_) => FocusTarget::CommandDock,
                            };
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        Key::Character(c) => {
                            let low = c.to_ascii_lowercase();
                            if event.repeat && matches!(low.as_str(), "b" | "z" | "q") { return; }
                            if low == "q" {
                                self.ui.sidebar_expanded = true;
                                self.ui.help_overlay_open = false;
                                self.telemetry.trigger_refresh(true);
                                self.show_toast("已刷新当前 Agent 额度", 0x34D399);
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            if low == "b" {
                                self.ui.sidebar_expanded = !self.ui.sidebar_expanded;
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            if low == "z" {
                                self.toggle_zoom();
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            if self.pane_direction_key(key,event.repeat) {
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            if let Ok(n) = low.parse::<u32>() {
                                if (1..=9).contains(&n) && self.layout.contains(PaneId(n)) {
                                    self.choose_pane(PaneId(n));
                                    if let Some(w) = &self.window { w.request_redraw(); }
                                    return;
                                }
                            }
                        }
                        _ => {}
                    }
                }

                // 全局 Ctrl+Shift 面板与剪贴板快捷键
                if ctrl && shift {
                    if let Key::Character(c) = &event.logical_key {
                        let low = c.to_ascii_lowercase();
                        if event.repeat && matches!(low.as_str(), "n" | "d" | "e" | "w" | "b" | "v") { return; }
                        match low.as_str() {
                            "n" | "d" | "e" => {
                                self.split_shell(match low.as_str() {
                                    "d" => Some(Dir::Right),
                                    "e" => Some(Dir::Down),
                                    _ => None,
                                });
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            "w" => {
                                self.request_close_pane(self.layout.focused);
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            "b" => {
                                self.ui.sidebar_expanded = !self.ui.sidebar_expanded;
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            "c" => {
                                if self.copy_selection() {
                                    if let Some(w) = &self.window { w.request_redraw(); }
                                }
                                return;
                            }
                            "v" => {
                                self.paste_from_clipboard();
                                if let Some(w) = &self.window { w.request_redraw(); }
                                return;
                            }
                            _ => {}
                        }
                    }
                }

                // 焦点分支处理
                match self.ui.focus_target {
                    FocusTarget::PaneTerminal(pid) => {
                        if self.mods == ModifiersState::SHIFT {
                            match &event.logical_key {
                                Key::Named(NamedKey::PageUp) => {
                                    if let Some(rt) = self.panes.get_mut(&pid) {
                                        let step = (rt.vt.rows() as i32 / 2).max(4);
                                        rt.vt.scroll_lines(step);
                                        if let Some(w) = &self.window { w.request_redraw(); }
                                    }
                                    return;
                                }
                                Key::Named(NamedKey::PageDown) => {
                                    if let Some(rt) = self.panes.get_mut(&pid) {
                                        let step = (rt.vt.rows() as i32 / 2).max(4);
                                        rt.vt.scroll_lines(-step);
                                        if let Some(w) = &self.window { w.request_redraw(); }
                                    }
                                    return;
                                }
                                _ => {}
                            }
                        }
                        if matches!(event.logical_key, Key::Named(NamedKey::Escape))
                            && self.ui.help_overlay_open
                        {
                            self.ui.help_overlay_open = false;
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        self.forward_terminal_key(pid, &event);
                    }
                    FocusTarget::CommandDock => {
                        if matches!(event.logical_key, Key::Named(NamedKey::Escape))
                            && (self.ui.inferring || !self.dock_queue.is_empty())
                        {
                            self.cancel_dock_queue();
                            self.show_toast("已取消待执行操作", 0xDB6D28);
                            if let Some(w) = &self.window { w.request_redraw(); }
                            return;
                        }
                        if self.ui.inline_banner.is_some() {
                            match &event.logical_key {
                                Key::Named(NamedKey::Enter) => {
                                    if !matches!(
                                        self.ui.inline_banner,
                                        Some(InlineBanner::Blocked { .. })
                                    ) {
                                        self.confirm_inline_banner(ctrl);
                                        if let Some(w) = &self.window { w.request_redraw(); }
                                        return;
                                    }
                                }
                                Key::Named(NamedKey::Escape) => {
                                    self.cancel_dock_queue();
                                    self.ui.agent_menu_open = false;
                                    self.ui.help_overlay_open = false;
                                    if let Some(w) = &self.window { w.request_redraw(); }
                                    return;
                                }
                                Key::Character(ch) => {
                                    if let Some(InlineBanner::PendingFix { candidates, .. }) = &self.ui.inline_banner {
                                        if let Ok(idx) = ch.parse::<usize>() {
                                            if idx >= 1 && idx <= candidates.len() {
                                                self.ui.dock_text = candidates[idx - 1].clone();
                                                self.ui.dock_cursor_byte = self.ui.dock_text.len();
                                                self.ui.inline_banner = None;
                                                self.refresh_live_route_hint();
                                                if let Some(w) = &self.window { w.request_redraw(); }
                                                return;
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }

                        let mut text_edited = false;
                        match &event.logical_key {
                            Key::Named(NamedKey::Tab) => {
                                self.ui.input_mode = self.ui.input_mode.cycle();
                                self.refresh_live_route_hint();
                            }
                            Key::Named(NamedKey::Escape) => {
                                self.ui.agent_menu_open = false;
                                self.ui.help_overlay_open = false;
                                self.ui.focus_target = FocusTarget::PaneTerminal(self.layout.focused);
                            }
                            Key::Named(NamedKey::Enter) => {
                                if !event.repeat { self.submit_dock_input(); }
                            }
                            Key::Named(NamedKey::ArrowUp) => {
                                if !self.dock_history.is_empty() {
                                    let next_idx = match self.dock_history_idx {
                                        None => {
                                            self.dock_draft = self.ui.dock_text.clone();
                                            self.dock_history.len() - 1
                                        }
                                        Some(0) => 0,
                                        Some(i) => i - 1,
                                    };
                                    self.dock_history_idx = Some(next_idx);
                                    self.ui.dock_text = self.dock_history[next_idx].clone();
                                    self.ui.dock_cursor_byte = self.ui.dock_text.len();
                                    text_edited = true;
                                }
                            }
                            Key::Named(NamedKey::ArrowDown) => {
                                if let Some(idx) = self.dock_history_idx {
                                    if idx + 1 < self.dock_history.len() {
                                        let next_idx = idx + 1;
                                        self.dock_history_idx = Some(next_idx);
                                        self.ui.dock_text = self.dock_history[next_idx].clone();
                                    } else {
                                        self.dock_history_idx = None;
                                        self.ui.dock_text = self.dock_draft.clone();
                                    }
                                    self.ui.dock_cursor_byte = self.ui.dock_text.len();
                                    text_edited = true;
                                }
                            }
                            Key::Named(NamedKey::Home) => {
                                self.ui.dock_cursor_byte = 0;
                            }
                            Key::Named(NamedKey::End) => {
                                self.ui.dock_cursor_byte = self.ui.dock_text.len();
                            }
                            Key::Named(NamedKey::Delete) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                if cur < self.ui.dock_text.len() {
                                    if let Some(ch) = self.ui.dock_text[cur..].chars().next() {
                                        self.ui.dock_text.replace_range(cur..cur + ch.len_utf8(), "");
                                        text_edited = true;
                                    }
                                }
                            }
                            Key::Named(NamedKey::Backspace) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                if cur > 0 {
                                    let prev = self.ui.dock_text[..cur]
                                        .char_indices()
                                        .next_back()
                                        .map(|(i, _)| i)
                                        .unwrap_or(0);
                                    self.ui.dock_text.replace_range(prev..cur, "");
                                    self.ui.dock_cursor_byte = prev;
                                    text_edited = true;
                                }
                            }
                            Key::Named(NamedKey::ArrowLeft) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                if cur > 0 {
                                    self.ui.dock_cursor_byte = self.ui.dock_text[..cur]
                                        .char_indices()
                                        .next_back()
                                        .map(|(i, _)| i)
                                        .unwrap_or(0);
                                }
                            }
                            Key::Named(NamedKey::ArrowRight) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                if cur < self.ui.dock_text.len() {
                                    if let Some(ch) = self.ui.dock_text[cur..].chars().next() {
                                        self.ui.dock_cursor_byte = cur + ch.len_utf8();
                                    }
                                }
                            }
                            Key::Named(NamedKey::Space) => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                self.ui.dock_text.insert(cur, ' ');
                                self.ui.dock_cursor_byte = cur + 1;
                                text_edited = true;
                            }
                            Key::Character(s) if !ctrl && !alt => {
                                let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                self.ui.dock_text.insert_str(cur, s);
                                self.ui.dock_cursor_byte = cur + s.len();
                                text_edited = true;
                            }
                            Key::Character(s) if ctrl && !alt => match s.to_ascii_lowercase().as_str() {
                                "u" => {
                                    self.ui.dock_text.clear();
                                    self.ui.dock_cursor_byte = 0;
                                    text_edited = true;
                                }
                                "a" => self.ui.dock_cursor_byte = 0,
                                "e" => self.ui.dock_cursor_byte = self.ui.dock_text.len(),
                                "k" => {
                                    let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                    self.ui.dock_text.truncate(cur);
                                    text_edited = true;
                                }
                                "w" => {
                                    let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
                                    let prefix = self.ui.dock_text[..cur].trim_end();
                                    let cut = prefix
                                        .char_indices()
                                        .rev()
                                        .find(|(_, c)| c.is_whitespace())
                                        .map(|(i, c)| i + c.len_utf8())
                                        .unwrap_or(0);
                                    self.ui.dock_text.replace_range(cut..cur, "");
                                    self.ui.dock_cursor_byte = cut;
                                    text_edited = true;
                                }
                                "v" => self.paste_from_clipboard(),
                                _ => {}
                            },
                            _ => {}
                        }
                        if text_edited {
                            self.refresh_live_route_hint();
                        }
                    }
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.drain_pty_and_events();
                self.redraw();
                if self.is_any_animating() {
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
            _ => {}
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.finish_resize(false);
        self.save_projects();
        self.renderer = None;
        self.window = None;
        self.start_model.take();
        for id in self.ui.runs.jobs.keys().copied().collect::<Vec<_>>() {
            self.remove_run(id);
        }
        for (_, pane) in std::mem::take(&mut self.panes) {
            self.retire_runtime(pane);
        }
        self.brain.shutdown();
        if let Some(rt) = self.rt.take() {
            // Only a full session shutdown joins pending cleanups, after the
            // window is gone. Detaching a window must leave its PTYs running.
            rt.block_on(async {
                self.memory.flush().await;
                while let Some(result) = self.retiring.join_next().await {
                    if let Err(e) = result {
                        tracing::warn!("退出时回收面板失败 {e}");
                    }
                }
            });
            rt.shutdown_background();
        }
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
#[path = "queue_test.rs"]
mod queue_test;
