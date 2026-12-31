mod overlays;
mod dock;
mod bars;
mod zoom_tabs;
pub(crate) mod layout_history;
use super::controller::shortcuts::Hints;
use super::motion::{norm_to_rect, MotionState};
use super::sidebar::{render_sidebar, ShellSidebarData};
use crate::render::theme::*;
use crate::render::{DrawLayer, DrawList, GlyphAtlas, GlyphInstance};
use crate::terminal::RenderGrid;
use nlsh_core::{
    AgentActivity, AgentKind, Axis, FocusTarget, InputMode, ModelIntent, PaneId,
};
use nlsh_layout::{LayoutSnapshot, LayoutTree, PaneRegistry};
use nlsh_telemetry::TelemetrySnapshot;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentLaunchPlacement {
    #[default]
    Auto,
    Stack,
    Floating,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveRouteHint {
    Bash,
    Nl,
    Spawn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneSelection {
    pub pane: PaneId,
    pub start: (usize, usize), // (row, col)
    pub end: (usize, usize),
}

impl PaneSelection {
    pub fn normalized_range(&self) -> ((usize, usize), (usize, usize)) {
        if self.start <= self.end {
            (self.start, self.end)
        } else {
            (self.end, self.start)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

#[derive(Debug, Clone)]
pub enum InlineBanner {
    PendingConfirm {
        pane: PaneId,
        cmd: String,
        risk: String,
    },
    ManualClose {
        pane: PaneId,
        reason: String,
        ends_session: bool,
    },
    PendingCloseConfirm {
        pane: PaneId,
        running: String,
        remaining_steps: Vec<ModelIntent>,
        raw_input: String,
    },
    BusyPaneWarning {
        pane: PaneId,
        running_proc: String,
        cmd: String,
        fallback_agent: AgentKind,
        fallback_cwd: PathBuf,
    },
    Blocked {
        until_ms: u64,
    },
    PendingFix {
        #[allow(dead_code)]
        original: String,
        candidates: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub enum HitTarget {
    Run(super::controller::runner::Action),
    Projects, ProjectRow(usize), ProjectEdit(&'static str),
    NoticeToggle, NoticeArea, NoticeMute, NoticeJump(PaneId),
    NoticeToggleRead(PaneId), NoticeReadAll, NoticeScopeToggle, NoticeViewToggle,
    NoticeLane(usize), NoticeToggleReadDrawer,
    GitOpen, GitArea, GitDiff, GitRow(usize),
    Hosts,
    Palette(Option<usize>),
    SidebarToggle,
    SidebarRefresh,
    SidebarArea,
    SidebarDirOpen(PathBuf),
    FileConfirm(bool),
    SidebarFileSelect(PathBuf),
    PaneHeader(PaneId),
    TopPanePill(PaneId),
    PaneList(PaneId),
    PickerRow(PaneId),
    Settings,
    Setting(usize),
    MenuHelp,
    HelpToggle,
    HelpOverlay,
    StackTab(PaneId),
    PaneZoom(PaneId),
    PaneFloat(PaneId),
    FloatResize(PaneId, i8, i8),
    PaneSplitRight(PaneId),
    PaneClose(PaneId),
    PaneBody(PaneId),
    ScrollToBottom(PaneId),
    Divider {
        path: Vec<bool>,
        axis: Axis,
        split_rect: [f32; 4],
    },
    DockArea,
    ModePill,
    AgentMenuBtn,
    ShortcutLock,
    LayoutHistory { redo: bool },
    AgentMenuOverlay,
    SpawnAgent(AgentKind),
    BannerConfirm,
    BannerCancel,
    BannerSecondary,
    FixCandidate(usize),
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub rect: [f32; 4],
    pub target: HitTarget,
}

pub(super) const SIDEBAR_AUTO_COLLAPSE_W: f32 = 820.0;

#[derive(Debug, Clone)]
pub struct UiState {
    pub runs: super::controller::runner::State,
    pub settings: Option<super::settings::Editor>,
    pub projects: super::project_ui::ProjectMenu,
    pub width: f32,  // 逻辑宽度
    pub height: f32, // 逻辑高度
    pub scale_factor: f32,
    pub focus_target: FocusTarget,
    pub window_focused: bool,
    pub input_mode: InputMode,
    pub live_route_hint: Option<LiveRouteHint>,
    pub dock_text: String,
    pub dock_cursor_byte: usize,
    pub ime_preedit: Option<(String, Option<(usize, usize)>)>,
    pub inferring: bool,
    pub(crate) menu_motion: super::menu::Motion,
    pub(crate) menu_help: Option<super::menu::Menu>,
    pub float_preview: Option<[f32; 4]>,
    pub window_maximized: bool,
    pub(crate) palette: Option<super::palette::Palette>,
    pub model_available: bool,
    pub(crate) dock_result:Option<super::dock_status::ResultHint>,
    pub model_loading: bool,
    pub starting: HashMap<PaneId, u64>,
    pub queued_inputs: usize,
    pub anim_phase: f32,
    pub recalled_tools: Vec<String>,
    pub inline_banner: Option<InlineBanner>,
    pub toast: Option<(String, u32, u64)>,
    pub agent_menu_open: bool,
    pub agent_index: usize,
    pub agent_query: String,
    pub agent_choices: Vec<AgentKind>,
    pub locked_panes: std::collections::HashSet<PaneId>,
    pub agent_placement: AgentLaunchPlacement,
    pub hints: Hints,
    pub help_overlay_open: bool,
    pub notices: super::notices::Center,
    pub git_picker: Option<super::sidebar::git::Picker>,
    pub git_busy: bool,
    pub picker: Option<super::picker::Picker>,
    pub selection: Option<PaneSelection>,
    pub dragging_divider: bool,
    pub(crate) history_hover: layout_history::Hover,
    pub hover_pos: Option<(f32, f32)>,
    pub ascii_icons: bool,
    pub sidebar_expanded: bool,
    pub sidebar_narrow_open: bool,
    pub shell_sidebar: ShellSidebarData,
    pub explorer: super::sidebar::explorer::Explorer,
    pub sidebar_scroll: usize,
    pub sidebar_quota_progress: f32,
    pub sidebar_last_agent: Option<AgentKind>,
    pub sidebar_width_anim: f32,
    pub motion: MotionState,
}

impl UiState {
    pub(super) fn sidebar_is_open(&self) -> bool {
        self.explorer.active
            || if self.width < SIDEBAR_AUTO_COLLAPSE_W {
                self.sidebar_narrow_open
            } else {
                self.sidebar_expanded
            }
    }

    pub(crate) fn toggle_sidebar(&mut self) {
        if self.width < SIDEBAR_AUTO_COLLAPSE_W {
            self.sidebar_narrow_open = !self.sidebar_narrow_open;
        } else {
            self.sidebar_expanded = !self.sidebar_expanded;
            self.sidebar_narrow_open = false;
        }
    }

    pub(crate) fn set_sidebar_open(&mut self, open: bool) {
        if self.width < SIDEBAR_AUTO_COLLAPSE_W {
            self.sidebar_narrow_open = open;
        } else {
            self.sidebar_expanded = open;
            if !open {
                self.sidebar_narrow_open = false;
            }
        }
    }

    pub(super) fn sidebar_target(&self) -> f32 {
        if self.sidebar_is_open() {
            self.sidebar_limit()
        } else {
            SIDEBAR_SQUASHED_W
        }
    }

    // Keep space for at least 160 px of workspace, including during a resize.
    fn sidebar_limit(&self) -> f32 {
        (self.width.max(360.) - 160. - 2. * PANE_GAP).min(SIDEBAR_EXPANDED_W)
    }

    pub(super) fn sidebar_width(&self) -> f32 {
        if self.sidebar_width_anim > 0. {
            self.sidebar_width_anim.clamp(SIDEBAR_SQUASHED_W, self.sidebar_limit())
        } else {
            self.sidebar_target()
        }
    }

    pub(super) fn sync_sidebar_width(&mut self) {
        self.sidebar_width_anim = self.sidebar_target();
        self.motion.was_sidebar_expanded = self.sidebar_width_anim > SIDEBAR_SQUASHED_W;
    }

    pub(crate) fn run_height(&self)->f32 {
        if self.height>=590. && self.runs.pinned() { (self.height*0.42).clamp(304.,450.).round() } else {0.}
    }
    pub(crate) fn run_focused(&self)->bool {
        self.runs.open && (!self.runs.passive || self.run_height()==0.)
    }
    pub(super) fn dock_height(&self,mini:bool)->f32{
        if !self.model_available{0.}else if mini{DOCK_MINI_H}else{DOCK_H}
    }

    pub(super) fn dock_focused(&self) -> bool {
        self.window_focused && !self.run_focused() && self.settings.is_none() && self.projects.selected.is_none() && !self.explorer.active && !self.notices.open && self.picker.is_none() && self.git_picker.is_none() && matches!(self.focus_target, FocusTarget::CommandDock)
    }
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            settings: None,
            runs: Default::default(),
            projects: Default::default(),
            width: 1360.0,
            height: 840.0,
            scale_factor: 1.0,
            focus_target: FocusTarget::PaneTerminal(PaneId(1)),
            window_focused: true,
            input_mode: InputMode::Auto,
            live_route_hint: None,
            dock_text: String::new(),
            dock_cursor_byte: 0,
            ime_preedit: None,
            inferring: false,
            menu_motion: Default::default(),
            menu_help: None,
            float_preview: None,
            window_maximized:false,
            palette: None,
            model_available: true,
            dock_result:None,
            model_loading: false,
            starting: HashMap::new(),
            queued_inputs: 0,
            anim_phase: 0.0,
            recalled_tools: Vec::new(),
            inline_banner: None,
            toast: None,
            agent_menu_open: false,
            agent_index: 0,
            agent_query: String::new(),
            agent_choices: std::iter::once(AgentKind::Shell).chain(AgentKind::all_agents().iter().copied()).collect(),
            locked_panes: Default::default(),
            agent_placement: AgentLaunchPlacement::Auto,
            hints: Hints::default(),
            help_overlay_open: false,
            notices: Default::default(),
            git_picker: None,
            git_busy: false,
            picker: None,
            selection: None,
            dragging_divider: false,
            history_hover: Default::default(),
            hover_pos: None,
            ascii_icons: false,
            sidebar_expanded: true,
            sidebar_narrow_open: false,
            shell_sidebar: ShellSidebarData::default(),
            explorer: Default::default(),
            sidebar_scroll: 0,
            sidebar_quota_progress: -1.0,
            sidebar_last_agent: None,
            sidebar_width_anim: 0.0,
            motion: MotionState::default(),
        }
    }
}

pub struct CockpitLayoutOut {
    pub draw_list: DrawList,
    pub hits: Vec<HitRegion>,
    pub ime_cursor_rect: [f32; 4],
    pub pane_grid_sizes: Vec<(PaneId, u16, u16)>,
    pub pane_body_rects: Vec<(PaneId, [f32; 4], f32, f32)>,

}

pub fn compute_workspace_rect(
    w: f32,
    h: f32,
    sidebar_w: f32,
    dock_h: f32,
) -> [f32; 4] {
    // 切分线经过间隔中心，各面板再向内收半个间隔。
    let ws_x = PANE_GAP + sidebar_w.round() + PANE_GAP * 0.5;
    let ws_y = TOP_BAR_H + PANE_GAP * 0.5;
    let ws_w = (w - ws_x - PANE_GAP * 0.5).max(160.0);
    let ws_h = (h - TOP_BAR_H - dock_h).max(80.0);
    [ws_x, ws_y, ws_w, ws_h]
}

pub(crate) fn point_in_rect(pos: Option<(f32, f32)>, r: [f32; 4]) -> bool {
    let Some((x, y)) = pos else { return false };
    x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3]
}

pub(crate) fn format_reset_countdown(resets_at: i64, now_sec: i64) -> String {
    if resets_at <= 0 || resets_at <= now_sec {
        return String::new();
    }
    let rem = resets_at - now_sec;
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    if h >= 24 {
        format!("{}d{}h", h / 24, h % 24)
    } else if h > 0 {
        format!("{h}h{m:02}m")
    } else {
        format!("{m}m")
    }
}

pub(crate) fn friendly_agent_name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Shell => "Shell",
        AgentKind::Claude => "Claude",
        AgentKind::Codex => "Codex",
        AgentKind::Agy => "Antigravity",
        AgentKind::Pi => "Pi",
        AgentKind::OpenCode => "OpenCode",
        AgentKind::External(name) => name,
    }
}

pub(crate) fn text_y_centered(box_y: f32, box_h: f32, font_size: f32) -> f32 {
    box_y + (box_h - font_size * 1.32) * 0.5
}

// 编号只在界面上简写，模型和命令仍使用 p1、p2 等稳定引用。
fn badge_width(id: PaneId) -> f32 {
    18.0 + id.0.checked_ilog10().unwrap_or(0) as f32 * 7.0
}

pub(super) fn pane_badge(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    id: PaneId,
    [x, center_y]: [f32; 2],
    color: u32,
    active: bool,
    alpha: f32,
) -> f32 {
    let w = badge_width(id);
    let y = center_y - 8.5;
    let text = id.0.to_string();
    let tw = atlas.measure_text_width_bold(&text, 11.0, false, true);
    layer.push_gradient_rect(
        x,
        y,
        w,
        17.0,
        5.0,
        rgba_hex(color, alpha * if active { 0.26 } else { 0.13 }),
        rgba_hex(color, alpha * if active { 0.16 } else { 0.08 }),
        0.65,
        rgba_hex(color, alpha * if active { 0.44 } else { 0.22 }),
        if active { 0.05 } else { 0.0 },
    );
    layer.push_text(
        atlas, &text, x + (w - tw) * 0.5, text_y_centered(y, 17.0, 11.0),
        11.0, if active { TEXT_PRIMARY } else { color }, alpha, false, true, None,
    );
    w
}

pub(super) enum AgentMark {
    Terminal,
    Glyph(&'static str),
}

pub(super) fn agent_mark(agent: AgentKind, ascii: bool) -> Option<AgentMark> {
    if ascii {return None;}
    if agent == AgentKind::Shell { return Some(AgentMark::Terminal); }
    // Stable codepoints in the bundled Sidekick Icons font (Lobe Icons).
    Some(AgentMark::Glyph(match agent.as_str(){
        "codex"=>"\u{f5000}", "claude"=>"\u{f5001}", "copilot"|"githubcopilot"=>"\u{f5002}",
        "cursor"=>"\u{f5003}", "opencode"=>"\u{f5004}", "agy"|"antigravity"=>"\u{f5005}",
        "grok"=>"\u{f5006}", "pi"=>"\u{f5007}", "devin"=>"\u{f5008}", _=>return None,
    }))
}

pub(super) fn draw_agent_mark(layer:&mut DrawLayer,atlas:&mut GlyphAtlas,agent:AgentKind,ascii:bool,
    [x,mid]:[f32;2],size:f32,alpha:f32)->bool {
    let Some(mark)=agent_mark(agent,ascii) else{return false;};
    match mark {
        AgentMark::Glyph(glyph) => {
            layer.push_text(atlas,glyph,x,text_y_centered(mid-size,size*2.,size),size,agent_color(agent),alpha,false,false,None);
        }
        AgentMark::Terminal => {
            // Draw the prompt inside the same square as a brand glyph, independent of the user font.
            let unit = size / 16.;
            let ink = rgba_hex(ACCENT_PRIMARY, alpha);
            layer.push_rounded_rect(x, mid-6.5*unit, size, 13.*unit, 3.*unit,
                rgba_hex(ACCENT_PRIMARY, 0.09*alpha), 1.25*unit, ink);
            for i in -3i32..=3 {
                let dx = 6. - i.abs() as f32 * 0.8;
                layer.push_rect(x+dx*unit, mid+(i as f32*0.8-0.5)*unit, 1.8*unit, 1.1*unit, ink);
            }
            layer.push_rect(x+8.5*unit, mid+2.*unit, 4.*unit, 1.4*unit, ink);
        }
    }
    true
}

pub(super) fn session_title(r: &nlsh_layout::PaneRecord) -> Option<&str> {
    let title = r.display_title();
    if r.agent == AgentKind::Shell && r.manual_title.is_none() && r.session_title.is_none()
        && (!r.command_running || matches!(title,"Shell 终端"|"新终端会话"|"常驻 Bash 终端"|"")) {
        return std::path::Path::new(&r.cwd).file_name().and_then(|s|s.to_str())
            .or_else(|| (!r.cwd.is_empty()).then_some(r.cwd.as_str()));
    }
    let base = title.strip_suffix(" 会话").or_else(|| title.strip_suffix(" 终端")).unwrap_or(title);
    let redundant = base.eq_ignore_ascii_case(r.agent.as_str())
        || base.eq_ignore_ascii_case(friendly_agent_name(r.agent));
    (!title.is_empty() && (r.manual_title.is_some() || !redundant)).then_some(title)
}

const HEADER_FONT: f32 = 12.0;
const HEADER_GAP: f32 = 8.0;

// 一次测量所有已登记的面板，切换焦点、放大或堆叠切页时保留列宽。
fn header_columns(atlas: &mut GlyphAtlas, registry: &PaneRegistry, ascii: bool) -> (f32, f32) {
    let mut number: f32 = 18.0;
    let mut kind: f32 = 16.0;
    for rec in registry.iter() {
        number = number.max(badge_width(rec.id));
        if agent_mark(rec.agent, ascii).is_some() { continue; }
        let name = friendly_agent_name(rec.agent);
        kind = kind.max(atlas.measure_text_width_bold(name, HEADER_FONT, false, true).ceil());
    }
    (number, kind)
}

// Equal row heights keep every tab and the terminal in the same screen
// position when switching. A short tile uses a single horizontal tab bar.
const FOLDED_H: f32 = PANE_HEADER_H;

// Limit folded headers to the space left after reserving a usable terminal.
fn stack_window(count: usize, active: usize, height: f32) -> std::ops::Range<usize> {
    let capacity = 1 + ((height - PANE_HEADER_H - 96.0) / FOLDED_H).max(0.0) as usize;
    let len = count.min(capacity);
    let first = active.saturating_sub(len / 2).min(count - len);
    first..first + len
}

pub fn render_cockpit(
    atlas: &mut GlyphAtlas,
    layout: &LayoutTree,
    registry: &PaneRegistry,
    grids: &HashMap<PaneId, RenderGrid>,
    telemetry: &TelemetrySnapshot,
    ui: &UiState,
    now_ms: u64,
) -> CockpitLayoutOut {
    let mut draw = DrawList::default();
    let mut hits: Vec<HitRegion> = Vec::new();
    let w = ui.width.max(360.0);
    let h = ui.height.max(260.0);

    let focused_rec = registry.get(layout.focused);
    let is_tui_sleep = matches!(ui.focus_target, FocusTarget::PaneTerminal(_))
        && (ui.locked_panes.contains(&layout.focused) || focused_rec.is_some_and(|r| r.is_busy_interactive()));
    let dock_h = ui.dock_height(is_tui_sleep);

    // 1. 顶部轻量指挥栏
    let snap = layout.snapshot();
    bars::render_top_bar(&mut draw, atlas, layout, &snap, registry, ui, w, &mut hits);

    // 2. 左侧上下文侧边栏 (Squash / Expand 平滑动画宽度)
    let target_sidebar_w = ui.sidebar_target();
    let sidebar_w = ui.sidebar_width();
    let draw_expanded = sidebar_w >= (SIDEBAR_SQUASHED_W + SIDEBAR_EXPANDED_W) * 0.45;
    let ws = compute_workspace_rect(w, h, sidebar_w, dock_h+ui.run_height());
    let [ws_x, ws_y, ws_w, ws_h] = ws;
    let sb_rect = [
        PANE_GAP,
        ws_y + PANE_GAP * 0.5,
        sidebar_w.round(),
        ws_h - PANE_GAP,
    ];
    render_sidebar(
        &mut draw,
        atlas,
        layout.focused,
        focused_rec,
        telemetry,
        ui,
        sb_rect,
        draw_expanded,
        now_ms,
        &mut hits,
    );

    // 3. BSP + Stack 多面板工作区（PTY 尺寸锁定终态矩形防闪烁；渲染坐标走平滑视觉插值）
    let target_ws = compute_workspace_rect(w, h, target_sidebar_w, dock_h+ui.run_height());

    let mut pane_grid_sizes = Vec::new();
    let mut pane_body_rects = Vec::new();
    let mut stack_rect_map: HashMap<PaneId, usize> = HashMap::new();
    for (idx, sb) in snap.stack_bars.iter().enumerate() {
        if let Some(&active_id) = sb.panes.get(sb.active_idx) {
            stack_rect_map.insert(active_id, idx);
        }
    }

    let (number_width, kind_width) = header_columns(atlas, registry, ui.ascii_icons);
    let term_pad_x = 14.0;
    let term_pad_y = 10.0;
    for (pane_id, norm) in &snap.visible_panes {
        let [_, _, tpw, tph] = norm_to_rect(*norm, target_ws);
        let tbody_w = (tpw - term_pad_x * 2.0).max(20.0);
        let folded = stack_rect_map.get(pane_id).map_or(0.0, |&idx| {
            let sb = &snap.stack_bars[idx];
            stack_window(sb.panes.len(), sb.active_idx, tph).len().saturating_sub(1) as f32 * FOLDED_H
        });
        let tbody_h = (tph - folded - PANE_HEADER_H - 1.0 - term_pad_y * 2.0).max(20.0);
        let tcols = (tbody_w / atlas.mono_cell_w).floor().max(8.0) as u16;
        let trows = (tbody_h / atlas.mono_line_h).floor().max(2.0) as u16;
        pane_grid_sizes.push((*pane_id, tcols, trows));
    }

    // 先绘制正在退场的 Ghost 面板（合入 Stack / 切换 / 关闭时的轻量残留过渡）
    if ui.motion.enabled && !ui.motion.ghosts.is_empty() {
        for g in &ui.motion.ghosts {
            let [gx, gy, gw, gh] = g.rect;
            if gw < 16.0 || gh < 16.0 || g.alpha < 0.02 {
                continue;
            }
            let g_layer = draw.add_layer(None);
            g_layer.push_rounded_rect(
                gx,
                gy,
                gw,
                gh,
                PANE_RADIUS,
                rgba_hex(BG_PANE_UNFOCUSED, g.alpha),
                1.0,
                rgba_hex(BORDER_SUBTLE, 0.65 * g.alpha),
            );
            let gh_layer = draw.add_layer(Some([
                (gx + 1.0).max(0.0) as u32,
                (gy + 1.0).max(0.0) as u32,
                (gw - 2.0).max(1.0) as u32,
                (gh - 2.0).max(1.0) as u32,
            ]));
            gh_layer.push_rounded_rect(
                gx + 12.0,
                gy + 1.0 + (PANE_HEADER_H - 6.0) * 0.5,
                6.0,
                6.0,
                3.0,
                rgba_hex(agent_color(g.agent), 0.7 * g.alpha),
                0.0,
                [0.0; 4],
            );
            let lbl = if g.title.is_empty() {
                friendly_agent_name(g.agent).to_string()
            } else {
                format!("{} · {}", friendly_agent_name(g.agent), g.title)
            };
            gh_layer.push_text(
                atlas,
                &lbl,
                gx + 24.0,
                text_y_centered(gy + 1.0, PANE_HEADER_H, 11.0),
                11.0,
                TEXT_SECONDARY,
                g.alpha,
                false,
                false,
                Some((gw - 36.0).max(20.0)),
            );
        }
    }

    if let Some([x, y, w, h]) = ui.motion.drop_slot {
        draw.add_layer(None).push_rounded_rect(
            x, y, w, h, PANE_RADIUS, rgba_hex(0x58A6FF, 0.09),
            1.5, rgba_hex(0x58A6FF, 0.65),
        );
    }

    let mut pane_render_items: Vec<(PaneId, super::motion::PaneVisualState, bool)> = snap
        .visible_panes
        .iter()
        .map(|(pane_id, norm)| {
            let target_rect = norm_to_rect(*norm, ws);
            let is_focused = *pane_id == layout.focused;
            let vis = ui.motion.pane_visual(*pane_id, target_rect, is_focused);
            (*pane_id, vis, is_focused)
        })
        .collect();
    pane_render_items.sort_by_key(|(id, vis, focused)| {
        if layout.floating.active(*id) { (true, false, false) }
        else { (false, vis.z_boost > 0.01, *focused) }
    });
    let mut over_float = false;
    let mut divider_index = None;
    let modal_open = ui.agent_menu_open
        || ui.settings.is_some()
        || ui.palette.is_some()
        || ui.projects.selected.is_some()
        || ui.projects.editor.is_some()
        || ui.git_picker.is_some()
        || ui.picker.is_some()
        || (ui.runs.open && ui.run_height() == 0.);

    let mut terminal_ime = None;
    for (pane_id, vis, is_focused) in pane_render_items {
        if is_focused && ui.motion.lifted.is_some() { continue; }
        let [px, py, pw, ph] = vis.rect;
        let floating = layout.floating.active(pane_id) && layout.zoomed.is_none();
        if floating {
            divider_index.get_or_insert(hits.len());
            over_float |= point_in_rect(ui.hover_pos, vis.rect);
            hits.push(HitRegion { rect: vis.rect, target: HitTarget::PaneBody(pane_id) });
        }
        let focus_t = vis.focus_t;
        let focus_fx = focus_t * if modal_open { 0.25 } else { 1.0 };
        let appear_t = vis.appear_t;
        let slide_y = vis.stack_slide_y.clamp(-term_pad_y, term_pad_y);

        let rec = registry.get(pane_id);
        let agent = rec.map(|r| r.agent).unwrap_or(AgentKind::Shell);
        let edge_col = focus_edge_color(agent);

        // 面板底板：克制精致的 1px 融合边框 + 顶边微高光 + 浮窗偏移投影
        {
            let bg_layer = draw.add_layer(None);
            if floating {
                bg_layer.push_drop_shadow(px, py, pw, ph, PANE_RADIUS, 26., 10., rgba_hex(0, 0.58));
            }
            if vis.z_boost > 0.01 {
                bg_layer.push_drop_shadow(
                    px,
                    py,
                    pw,
                    ph,
                    PANE_RADIUS,
                    14.0 * vis.z_boost,
                    6.0 * vis.z_boost,
                    rgba_hex(0x000000, 0.4 * vis.z_boost),
                );
            }
            if focus_fx > 0.02 {
                bg_layer.push_shadow(
                    px,
                    py,
                    pw,
                    ph,
                    PANE_RADIUS,
                    7.0,
                    rgba_hex(edge_col, 0.11 * focus_fx * appear_t),
                );
            }
            let focused_border = lerp_rgba(
                rgba_hex(BORDER_STRONG, 0.9 * appear_t),
                rgba_hex(edge_col, 0.85 * appear_t),
                0.58,
            );
            bg_layer.push_gradient_rect(
                px,
                py,
                pw,
                ph,
                PANE_RADIUS,
                lerp_hex(BG_PANE_UNFOCUSED, BG_L1_FOCUSED, focus_t, appear_t),
                lerp_hex(BG_PANE_UNFOCUSED, BG_L1, focus_t, appear_t),
                1.0 + 0.25 * focus_fx,
                lerp_rgba(
                    rgba_hex(BORDER_SUBTLE, 0.78 * appear_t),
                    focused_border,
                    focus_fx,
                ),
                (0.035 + 0.05 * focus_fx) * appear_t,
            );
        }

        let layer = draw.add_layer(Some([
            (px + 1.0).max(0.0) as u32,
            (py + 1.0).max(0.0) as u32,
            (pw - 2.0).max(1.0) as u32,
            (ph - 2.0).max(1.0) as u32,
        ]));

        let mut header_y = py + 1.;
        let mut cur_y = header_y + PANE_HEADER_H;
        let bottom = py + ph;
        let mut position = None;
        let mut compact_stack = None;
        if let Some(&idx) = stack_rect_map.get(&pane_id) {
            let sb = &snap.stack_bars[idx];
            let rows = stack_window(sb.panes.len(), sb.active_idx, ph);
            let first = rows.start;
            header_y += (sb.active_idx - first) as f32 * FOLDED_H;
            cur_y += rows.len().saturating_sub(1) as f32 * FOLDED_H;
            if rows.len() == 1 {
                compact_stack = Some(&sb.panes);
            } else {
                position = Some(format!("{}/{}", sb.active_idx + 1, sb.panes.len()));
            }
            for i in rows {
                if i == sb.active_idx { continue; }
                let id = sb.panes[i];
                let y = py + 1. + (i - first) as f32 * FOLDED_H;
                let rect = [px + 1., y, (pw - 2.).max(1.), FOLDED_H];
                hits.push(HitRegion { rect, target: HitTarget::StackTab(id) });
                let hover = point_in_rect(ui.hover_pos, rect);
                layer.push_rect(rect[0], y, rect[2], FOLDED_H,
                    rgba_hex(if hover { BG_HOVER } else { BG_L0 }, if hover { 0.72 } else { 0.42 } * appear_t));
                layer.push_rect(rect[0], y + FOLDED_H - 1., rect[2], 1., rgba_hex(BORDER_SUBTLE, 0.65 * appear_t));
                let record = registry.get(id);
                let kind = record.map_or(AgentKind::Shell, |r| r.agent);
                let x = px + term_pad_x;
                pane_badge(layer, atlas, id, [x, y + FOLDED_H * 0.5], focus_edge_color(kind), false, appear_t);
                let label = text_y_centered(y, FOLDED_H, HEADER_FONT);
                let x = x + number_width + HEADER_GAP;
                if !draw_agent_mark(layer,atlas,kind,ui.ascii_icons,[x,y+FOLDED_H*0.5],14.,appear_t) {
                    layer.push_text(atlas, friendly_agent_name(kind), x, label, HEADER_FONT,
                        TEXT_SECONDARY, appear_t, false, true, Some(kind_width));
                }
                if let Some(record) = record {
                    let x = x + kind_width + 2. * HEADER_GAP;
                    let room = px + pw - x - 30.;
                    if room > 24. {
                        layer.push_text(atlas, session_title(record).unwrap_or_default(), x, label, HEADER_FONT,
                            TEXT_MUTED, appear_t, false, false, Some(room));
                    }
                    if record.activity != AgentActivity::Idle {
                        layer.push_rounded_rect(px+pw-18., y+(FOLDED_H-6.)/2., 6., 6., 3.,
                            rgba_hex(activity_color(record.activity), appear_t), 0., [0.;4]);
                    }
                }
            }
        }
        let header_r = [px + 1.0, header_y, (pw - 2.0).max(10.0), PANE_HEADER_H];
        layer.push_gradient_rect(
            header_r[0],
            header_r[1],
            header_r[2],
            PANE_HEADER_H,
            0.0,
            lerp_rgba(
                rgba_hex(BG_L2, 0.32 * appear_t),
                rgba_hex(BG_L2, 0.52 * appear_t),
                focus_t,
            ),
            lerp_rgba(
                rgba_hex(BG_L2, 0.14 * appear_t),
                rgba_hex(BG_L2, 0.24 * appear_t),
                focus_t,
            ),
            0.0,
            [0.0; 4],
            0.0,
        );
        if let Some(r) = rec.filter(|r| r.agent.is_agent() && matches!(r.activity,AgentActivity::WaitingConfirm|AgentActivity::Error)) {
            let ind_w = (pw - PANE_RADIUS * 2.4).max(16.0);
            layer.push_rounded_rect(px + (pw - ind_w) * 0.5, header_y + 0.5, ind_w, 1.5, 0.75,
                rgba_hex(activity_color(r.activity), appear_t * 0.9), 0., [0.; 4]);
        } else if focus_fx > 0.02 && (layout.zoomed.is_none() || position.is_some()) {
            let max_ind = (pw - PANE_RADIUS * 3.0).max(20.0);
            let ind_w = (max_ind * 0.38).clamp(28.0, 140.0).min(max_ind) * (0.65 + 0.35 * focus_fx);
            layer.push_rounded_rect(
                px + (pw - ind_w) * 0.5,
                header_y + 0.5,
                ind_w,
                1.5,
                0.75,
                rgba_hex(edge_col, 0.78 * focus_fx * appear_t),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_rect(
            px + term_pad_x,
            header_y + PANE_HEADER_H - 1.0,
            (pw - 2.0 * term_pad_x).max(4.0),
            1.0,
            rgba_hex(BORDER_SUBTLE, 0.55 * appear_t),
        );

        // 头部空白处点击切换焦点（后注册的操作按钮与 Stack 页签优先级更高）
        hits.push(HitRegion {
            rect: [px, header_y, pw, PANE_HEADER_H],
            target: HitTarget::PaneHeader(pane_id),
        });

        // 空闲状态采用弱色，运行和确认状态使用强调色。
        let show_actions = is_focused || point_in_rect(ui.hover_pos, header_r);
        let mut right_edge = px + pw - 8.0;
        if show_actions && pw > 220.0 {
            right_edge = bars::render_pane_header_actions(
                layer,
                atlas,
                pane_id,
                header_y,
                right_edge,
                layout.zoomed == Some(pane_id),
                layout.floating.active(pane_id),
                ui.hover_pos,
                &mut hits,
            );
        }

        if let Some(r) = rec {
            if r.activity != AgentActivity::Idle || pw >= 300.0 {
                let status_s = crate::ui::i18n::activity_label(r.activity, agent);
                let sw = atlas.measure_text_width(status_s, 11.0, false);
                let dot_sz = 5.0;
                let dot_gap = 6.0;
                let st_col = if r.activity == AgentActivity::Idle {
                    if agent.is_agent() { STATUS_GREEN } else { TEXT_MUTED }
                } else {
                    activity_color(r.activity)
                };
                if right_edge - sw - dot_sz - dot_gap > px + 110.0 {
                    right_edge -= sw;
                    layer.push_text(
                        atlas,
                        status_s,
                        right_edge,
                        text_y_centered(header_y, PANE_HEADER_H, 11.0),
                        11.0,
                        if r.activity == AgentActivity::Idle { TEXT_MUTED } else { st_col },
                        0.94 * appear_t,
                        false,
                        false,
                        None,
                    );
                    right_edge -= dot_gap + dot_sz;
                    layer.push_rounded_rect(
                        right_edge,
                        header_y + (PANE_HEADER_H - dot_sz) * 0.5,
                        dot_sz,
                        dot_sz,
                        dot_sz * 0.5,
                        rgba_hex(st_col, if r.activity == AgentActivity::Idle && !agent.is_agent() { 0.6 } else { 0.92 } * appear_t),
                        0.0,
                        [0.0; 4],
                    );
                    right_edge -= 10.0;
                }
            }
        }

        if compact_stack.is_some() || (layout.zoomed == Some(pane_id) && position.is_none()) {
            let x = px + term_pad_x;
            let ids = compact_stack.cloned().unwrap_or_else(|| zoom_tabs::global_ids(&snap));
            zoom_tabs::render(layer, atlas, ui, registry, ids,
                pane_id, [x, header_y, right_edge - x, PANE_HEADER_H], appear_t, &mut hits);
        } else {
            let mut hx = px + term_pad_x;
            let label_y = text_y_centered(header_y, PANE_HEADER_H, HEADER_FONT);
            if let Some(pos) = position {
                let width = atlas.measure_text_width(&pos, 10.5, false) + 12.;
                if right_edge - width > px + 90. {
                    right_edge -= width;
                    let pill_y = header_y + (PANE_HEADER_H - 18.) * 0.5;
                    hits.push(HitRegion {
                        rect: [right_edge - 2., header_y, width + 4., PANE_HEADER_H],
                        target: HitTarget::PaneList(pane_id),
                    });
                    layer.push_rounded_rect(
                        right_edge,
                        pill_y,
                        width,
                        18.,
                        5.,
                        rgba_hex(BG_L3, 0.8 * appear_t),
                        0.75,
                        rgba_hex(BORDER_SUBTLE, 0.9 * appear_t),
                    );
                    layer.push_text(
                        atlas,
                        &pos,
                        right_edge + 6.,
                        text_y_centered(pill_y, 18., 10.5),
                        10.5,
                        TEXT_SECONDARY,
                        appear_t,
                        false,
                        false,
                        None,
                    );
                    right_edge -= HEADER_GAP;
                }
            }
            {
                pane_badge(
                    layer, atlas, pane_id, [hx, header_y + PANE_HEADER_H * 0.5],
                    focus_edge_color(agent), is_focused, appear_t,
                );
                hx += number_width + HEADER_GAP;
                let available = right_edge - hx - HEADER_GAP;
                if available >= 16.0 && !draw_agent_mark(layer,atlas,agent,ui.ascii_icons,
                    [hx,header_y+PANE_HEADER_H*0.5],14.,appear_t) {
                    layer.push_text(
                        atlas, friendly_agent_name(agent), hx, label_y, HEADER_FONT,
                        if is_focused { TEXT_PRIMARY } else { TEXT_SECONDARY },
                        appear_t, false, true, Some(available),
                    );
                }
                hx += kind_width + HEADER_GAP;
            }

            // 右侧按钮仅改变可见宽度，路径或摘要的起点不随焦点移动。
            let title_x = hx + HEADER_GAP;
            let title_end = right_edge - HEADER_GAP;
            if let Some(title) = rec.and_then(session_title) {
                let available = title_end - title_x;
                if available >= 32.0 {
                    layer.push_rect(
                        hx, header_y + (PANE_HEADER_H - 12.0) * 0.5, 1.0, 12.0,
                        rgba_hex(BORDER_STRONG, 0.75 * appear_t),
                    );
                    layer.push_text(
                        atlas, title, title_x, label_y, HEADER_FONT,
                        TEXT_MUTED, appear_t, false, false, Some(available),
                    );
                }
            }
        }

        // 终端字符网格区（扩大呼吸留白 + Stack 切页纵向滑入）
        let body_x = px + term_pad_x;
        let body_y = cur_y + term_pad_y + slide_y;
        let vis_w = (pw - term_pad_x * 2.0).max(20.0);
        let vis_h = (bottom - cur_y - term_pad_y * 2.0).max(20.0);

        let vis_cols = (vis_w / atlas.mono_cell_w).floor().max(8.0) as u16;
        let vis_rows = (vis_h / atlas.mono_line_h).floor().max(2.0) as u16;
        pane_body_rects.push((
            pane_id,
            [body_x, body_y, vis_w, vis_h],
            atlas.mono_cell_w,
            atlas.mono_line_h,
        ));

        hits.push(HitRegion {
            rect: [px, cur_y, pw, (bottom - cur_y).max(1.0)],
            target: HitTarget::PaneBody(pane_id),
        });

        let text_alpha = (0.86 + 0.14 * focus_t) * appear_t;
        let sel_range = ui
            .selection
            .filter(|s| s.pane == pane_id && !s.is_empty())
            .map(|s| s.normalized_range());

        if let Some(start) = ui.starting.get(&pane_id) {
            let elapsed = now_ms.saturating_sub(*start) as f32;
            // Fast launches never flash a placeholder. Never write it to scrollback.
            if elapsed > 100. && vis_w >= 88. && vis_h >= 26. {
                let alpha = if ui.motion.enabled {
                    ((elapsed - 100.) / 120.).min(1.) * (0.82 + 0.16 * (elapsed * 0.005).sin())
                } else { 1. } * appear_t;
                let x = body_x + (vis_w - 66.) * 0.5;
                let y = body_y + vis_h * 0.5;
                layer.push_rounded_rect(x, y-3., 6., 6., 3., rgba_hex(ACCENT_PRIMARY, alpha), 0., [0.;4]);
                layer.push_text(atlas, crate::ui::i18n::t("启动中…", "Starting…"), x+14., text_y_centered(y-12.,24.,12.),
                    12., TEXT_SECONDARY, alpha, false, false, None);
            }
        } else if let Some(grid) = grids.get(&pane_id) {
            let cw = atlas.mono_cell_w;
            let lh = atlas.mono_line_h;
            let fsize = atlas.mono_font_size;
            terminal_cells(layer, atlas, grid, [body_x,body_y], (vis_cols,vis_rows), sel_range, appear_t,text_alpha);

            if grid.cursor_visible && grid.cursor_row < vis_rows && grid.cursor_col < vis_cols {
                let cur_x = body_x + grid.cursor_col as f32 * cw;
                let cur_y_px = body_y + grid.cursor_row as f32 * lh;
                let cursor_col = if ui.window_focused && !ui.agent_menu_open && !ui.explorer.active && matches!(ui.focus_target, FocusTarget::PaneTerminal(id) if id == pane_id)
                {
                    rgba_hex(agent_color(agent), 0.78 * appear_t)
                } else {
                    rgba_hex(TEXT_MUTED, 0.35 * appear_t)
                };
                let [x, y, width, height] = grid.cursor_rect(cur_x, cur_y_px, cw, lh);
                layer.push_rect(x, y, width, height, cursor_col);
            }

            // 历史滚屏回底悬浮胶囊
            if grid.display_offset > 0 {
                let pill = if crate::ui::i18n::is_en() {
                    format!("↓ Bottom (+{})", grid.display_offset)
                } else {
                    format!("↓ 回到底部 (+{})", grid.display_offset)
                };
                let pw_btn = atlas.measure_text_width(&pill, 11.0, false) + 18.0;
                let pr = [
                    (px + pw - pw_btn - 14.0).max(px + 8.0),
                    (bottom - 32.0).max(cur_y + 4.0),
                    pw_btn,
                    22.0,
                ];
                let hov = point_in_rect(ui.hover_pos, pr);
                layer.push_drop_shadow(pr[0], pr[1], pr[2], pr[3], 7.0, 12.0, 4.0, rgba_hex(0x000000, 0.45 * appear_t));
                layer.push_gradient_rect(
                    pr[0],
                    pr[1],
                    pr[2],
                    pr[3],
                    7.0,
                    rgba_hex(if hov { BG_HOVER } else { BG_L3 }, 0.97 * appear_t),
                    rgba_hex(if hov { BG_L3 } else { BG_L2 }, 0.97 * appear_t),
                    0.85,
                    rgba_hex(ACCENT_PRIMARY, if hov { 0.85 } else { 0.55 } * appear_t),
                    0.07 * appear_t,
                );
                layer.push_text(
                    atlas,
                    &pill,
                    pr[0] + 9.0,
                    text_y_centered(pr[1], pr[3], 11.0),
                    11.0,
                    ACCENT_PRIMARY,
                    appear_t,
                    false,
                    true,
                    None,
                );
                hits.push(HitRegion {
                    rect: pr,
                    target: HitTarget::ScrollToBottom(pane_id),
                });
            }
            // TUI 可能关闭硬件光标，但 PTY 仍提供逻辑行列。
            if ui.focus_target == FocusTarget::PaneTerminal(pane_id) && ui.projects.editor.is_none() && !ui.agent_menu_open && !ui.explorer.active {
                let mut x = body_x + (grid.cursor_col as f32 * cw).min((vis_w - cw).max(0.));
                let y = body_y + (grid.cursor_row as f32 * lh).min((vis_h - lh).max(0.));
                if let Some((pre, cursor)) = &ui.ime_preedit {
                    let width = atlas.measure_text_width(pre, fsize, true).min(vis_w);
                    x = x.min(body_x + vis_w - width);
                    let overlay = draw.add_layer(None);
                    overlay.push_rect(x, y, width, lh, rgba_hex(BG_L0, 1.));
                    overlay.push_text(atlas, pre, x, text_y_centered(y, lh, fsize), fsize,
                        TEXT_PRIMARY, 1., true, false, Some(width));
                    overlay.push_rect(x, y + lh - 1., width, 1., rgba_hex(TEXT_SECONDARY, 0.8));
                    let part = pre.get(..cursor.map_or(pre.len(), |c| c.0)).unwrap_or(pre);
                    x += atlas.measure_text_width(part, fsize, true).min(width);
                }
                terminal_ime = Some([x.min(body_x + vis_w - 2.), y, 2., lh]);
            }


        }
        if floating {
            for (ex, ey) in [(-1,0),(1,0),(0,-1),(0,1),(-1,-1),(1,-1),(-1,1),(1,1)] {
                let size = if ex * ey == 0 { 5. } else { 11. };
                let x = if ex > 0 { px + pw - size } else { px };
                let y = if ey > 0 { py + ph - size } else { py };
                hits.push(HitRegion {
                    rect: [x, y, if ex == 0 { pw } else { size }, if ey == 0 { ph } else { size }],
                    target: HitTarget::FloatResize(pane_id, ex, ey),
                });
            }
        }
    }

    if let Some([x, y, w, h]) = ui.motion.lifted {
        let layer = draw.add_layer(None);
        let agent = registry.get(layout.focused).map(|r| r.agent).unwrap_or(AgentKind::Shell);
        let label = format!("{}   {}", layout.focused.0, friendly_agent_name(agent));
        layer.push_drop_shadow(x, y, w, h, 9., 18., 8., rgba_hex(0, 0.48));
        layer.push_gradient_rect(x, y, w, h, 9., rgba_hex(BG_L3, 0.98), rgba_hex(BG_L2, 0.98), 1., rgba_hex(ACCENT_PRIMARY, 0.78), 0.08);
        layer.push_text(atlas, &label, x + 14., text_y_centered(y, h, 12.), 12.,
            TEXT_PRIMARY, 1., false, true, Some((w - 24.).max(1.)));
    } else if !ui.motion.enabled || !ui.motion.moving_edges {
        // 边界还在移动时，避免最终分隔线热区拦截面板点击。
        let div_layer = draw.add_layer(None);
        for div in &snap.dividers {
            let sx = ws_x + div.split_rect.x * ws_w;
            let sy = ws_y + div.split_rect.y * ws_h;
            let sw = div.split_rect.w * ws_w;
            let sh = div.split_rect.h * ws_h;
            let div_r = match div.axis {
                Axis::Vertical => [(sx + sw * div.ratio).round() - PANE_GAP * 0.5, sy, PANE_GAP, sh],
                Axis::Horizontal => [sx, (sy + sh * div.ratio).round() - PANE_GAP * 0.5, sw, PANE_GAP],
            };
            if ui.dragging_divider || (!over_float && point_in_rect(ui.hover_pos, div_r)) {
                match div.axis {
                    Axis::Vertical => {
                        let handle_h = ((sh - 24.0) * 0.42).clamp(28.0, 120.0).min((sh - 8.0).max(8.0));
                        let hy = sy + (sh - handle_h) * 0.5;
                        let hx = div_r[0] + (PANE_GAP - 3.0) * 0.5;
                        div_layer.push_shadow(hx, hy, 3.0, handle_h, 1.5, 4.0, rgba_hex(ACCENT_PRIMARY, 0.32));
                        div_layer.push_rounded_rect(hx, hy, 3.0, handle_h, 1.5, rgba_hex(ACCENT_PRIMARY, 0.88), 0.0, [0.0; 4]);
                    }
                    Axis::Horizontal => {
                        let handle_w = ((sw - 24.0) * 0.42).clamp(28.0, 120.0).min((sw - 8.0).max(8.0));
                        let hx = sx + (sw - handle_w) * 0.5;
                        let hy = div_r[1] + (PANE_GAP - 3.0) * 0.5;
                        div_layer.push_shadow(hx, hy, handle_w, 3.0, 1.5, 4.0, rgba_hex(ACCENT_PRIMARY, 0.32));
                        div_layer.push_rounded_rect(hx, hy, handle_w, 3.0, 1.5, rgba_hex(ACCENT_PRIMARY, 0.88), 0.0, [0.0; 4]);
                    }
                }
            }
            hits.insert(divider_index.unwrap_or(hits.len()), HitRegion {
                rect: div_r,
                target: HitTarget::Divider {
                    path: div.path.clone(),
                    axis: div.axis,
                    split_rect: [sx, sy, sw, sh],
                },
            });
        }
    }

    if let Some([x, y, w, h]) = ui.float_preview {
        draw.add_layer(None).push_rounded_rect(x, y, w, h, PANE_RADIUS,
            rgba_hex(ACCENT_PRIMARY, 0.12), 1.5, rgba_hex(ACCENT_PRIMARY, 0.85));
    }

    // 状态和确认操作与输入共用一行，不参与工作区尺寸计算。
    let dock_y = h - dock_h - ui.run_height();
    let dock_ime = dock::render_command_dock(
        &mut draw,
        atlas,
        layout,
        focused_rec,
        ui,
        is_tui_sleep,
        dock_y,
        dock_h,
        w,
        &mut hits,
    );

    if ui.run_height()>0. {
        super::controller::runner::render(&mut draw, atlas, ui, layout, &mut hits);
    }
    let mut ime_cursor_rect = terminal_ime.unwrap_or(dock_ime);
    // 5. 浮层：+ Agent 菜单 / 快捷键速查
    overlays::render_overlays(
        &mut draw,
        atlas,
        telemetry,
        ui,
        w,
        &mut hits,
        &mut ime_cursor_rect,
    );

    if ui.projects.selected.is_some() || ui.projects.editor.is_some() {
        hits.clear();
        super::project_ui::render(&mut draw, atlas, ui, &mut hits, &mut ime_cursor_rect);
    } else if let Some(p) = &ui.git_picker {
        hits.clear();
        super::sidebar::git::render(&mut draw, atlas, ui, p, &mut hits);
    } else if let Some(selected) = &ui.picker {
        hits.clear();
        super::picker::render(&mut draw, atlas, registry, ui, layout, selected, &mut hits);
    } else {
        super::notices::render(&mut draw, atlas, registry, layout.focused, ui, &mut hits, now_ms);
        if let Some((msg, accent, until)) = &ui.toast {
            if now_ms < *until && !ui.notices.open && !ui.help_overlay_open && !ui.agent_menu_open {
                let width = (atlas.measure_text_width(msg, 12., false) + 40.).clamp(160., 420.).min(w - 28.);
                let x = w - width - 14.;
                let y = TOP_BAR_H + if ui.notices.popup_until > now_ms { 84. } else { PANE_HEADER_H + 14. };
                let layer = draw.add_layer(None);
                layer.push_drop_shadow(x, y, width, 42., 9., 16., 6., rgba_hex(0, 0.5));
                layer.push_gradient_rect(x, y, width, 42., 9., rgba_hex(BG_L3, 0.99), rgba_hex(BG_L2, 0.99), 1., rgba_hex(BORDER_STRONG, 0.95), 0.08);
                layer.push_rounded_rect(x + 12., y + 12., 3., 18., 1.5, rgba_hex(*accent, 1.), 0., [0.; 4]);
                layer.push_text(atlas, msg, x + 24., text_y_centered(y, 42., 12.), 12., TEXT_PRIMARY, 1., false, false, Some(width - 36.));
            }
        }
    }

    if !ui.notices.open && !ui.help_overlay_open && !ui.agent_menu_open && ui.settings.is_none() {
        layout_history::render(&mut draw, atlas, layout, ui, &hits);
    }

    if let Some(editor) = &ui.settings {
        hits.clear();
        super::settings::render(&mut draw, atlas, ui, &mut hits, editor);
    }
    if ui.runs.open && ui.run_height()==0. {
        hits.clear();
        super::controller::runner::render(&mut draw, atlas, ui, layout, &mut hits);
    }
    super::sidebar::file_ops::render(&mut draw, atlas, ui, &mut hits, &mut ime_cursor_rect);
    super::menu::render(layout,&mut draw, atlas, ui, &mut hits);
    if let Some(p)=&ui.palette {
        hits.clear();
        ime_cursor_rect=p.render(&mut draw,atlas,ui,&mut hits);
    }
    CockpitLayoutOut {
        draw_list: draw,
        hits,
        ime_cursor_rect,
        pane_grid_sizes,
        pane_body_rects,
    }
}


#[cfg(test)]
mod tests;

#[allow(clippy::too_many_arguments)]
pub(crate) fn terminal_cells(layer:&mut DrawLayer,atlas:&mut GlyphAtlas,grid:&RenderGrid,
    [body_x,body_y]:[f32;2],(vis_cols,vis_rows):(u16,u16),
    sel_range:Option<((usize,usize),(usize,usize))>,appear_t:f32,text_alpha:f32){
    let cw=atlas.mono_cell_w;
    let lh=atlas.mono_line_h;
    let default_bg = [0x12, 0x15, 0x1D, 0xFF];
    let sf = atlas.scale_factor.max(1.0);
    let fsize = atlas.mono_font_size;
    let max_r = grid.rows.min(vis_rows);
    let max_c = grid.cols.min(vis_cols);

    for r in 0..max_r {
        let ry = body_y + r as f32 * lh;
        for c in 0..max_c {
            let idx = r as usize * grid.cols as usize + c as usize;
            let cell = &grid.cells[idx];
            let cx = body_x + c as f32 * cw;
            if cell.bg != default_bg {
                layer.push_rect(cx, ry, cw, lh, rgba_u8(resolve_term_fg(cell.bg), appear_t));
            }
            if let Some(((sr, sc), (er, ec))) = sel_range {
                let ru = r as usize;
                let cu = c as usize;
                let in_sel = (ru > sr && ru < er)
                    || (ru == sr && ru == er && cu >= sc && cu <= ec)
                    || (ru == sr && ru < er && cu >= sc)
                    || (ru == er && ru > sr && cu <= ec);
                if in_sel {
                    layer.push_rect(cx, ry, cw, lh, rgba_hex(SELECTION_BG, 0.22 * appear_t));
                }
            }
            if cell.wide_spacer || cell.ch == ' ' || cell.ch == '\0' {
                continue;
            }
            if let Some(pg) = atlas.mono_char_glyph(cell.ch, fsize, cell.bold, cell.italic) {
                let col = if pg.entry.is_color {
                    [1.0, 1.0, 1.0, text_alpha]
                } else {
                    rgba_u8(resolve_term_fg(cell.fg), text_alpha)
                };
                layer.glyphs.push(GlyphInstance {
                    rect: [
                        ((cx + pg.x) * sf).round() / sf,
                        ((ry + pg.y) * sf).round() / sf,
                        pg.w,
                        pg.h,
                    ],
                    uv: pg.entry.uv,
                    color: col,
                });
            }
            if cell.underline {
                layer.push_rect(
                    cx,
                    ry + lh - 2.0,
                    cw,
                    1.0,
                    rgba_u8(cell.fg, text_alpha),
                );
            }
        }
    }

}
