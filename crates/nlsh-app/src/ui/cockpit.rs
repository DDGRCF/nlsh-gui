#[path="zoom_tabs.rs"]
mod zoom_tabs;
#[path="layout_history.rs"]
mod layout_history;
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
    Current,
    SplitRight,
    SplitDown,
    Stack,
}

impl AgentLaunchPlacement {
    pub(super) const MODES: [Self; 5] = [Self::Auto, Self::SplitRight, Self::SplitDown, Self::Stack, Self::Current];
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Current => "原地",
            Self::SplitRight => "右侧",
            Self::SplitDown => "下方",
            Self::Stack => "堆叠",
        }
    }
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
    GitOpen, GitArea, GitDiff, GitRow(usize),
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
    AgentPlacementMode(AgentLaunchPlacement),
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
    pub window_maximized: bool,
    pub model_available: bool,
    pub(crate) dock_result:Option<super::dock_status::ResultHint>,
    pub model_loading: bool,
    pub starting: HashMap<PaneId, u64>,
    pub queued_inputs: usize,
    pub bg_summarizing: bool,
    pub anim_phase: f32,
    pub recalled_tools: Vec<String>,
    pub inline_banner: Option<InlineBanner>,
    pub toast: Option<(String, u32, u64)>,
    pub agent_menu_open: bool,
    pub agent_index: usize,
    pub agent_choices: Vec<AgentKind>,
    pub locked_panes: std::collections::HashSet<PaneId>,
    pub agent_placement: AgentLaunchPlacement,
    pub hints: Hints,
    pub help_overlay_open: bool,
    pub notices: super::notices::Center,
    pub git_picker: Option<super::git::Picker>,
    pub git_busy: bool,
    pub picker: Option<super::picker::Picker>,
    pub selection: Option<PaneSelection>,
    pub dragging_divider: bool,
    pub(crate) history_hover: layout_history::Hover,
    pub hover_pos: Option<(f32, f32)>,
    pub ascii_icons: bool,
    pub sidebar_expanded: bool,
    pub shell_sidebar: ShellSidebarData,
    pub explorer: super::explorer::Explorer,
    pub sidebar_scroll: usize,
    pub sidebar_quota_progress: f32,
    pub sidebar_last_agent: Option<AgentKind>,
    pub sidebar_width_anim: f32,
    pub motion: MotionState,
}

impl UiState {
    pub(super) fn explorer_overlay(&self) -> bool {
        self.explorer.active && (!self.sidebar_expanded || self.width < 640.0)
    }

    pub(super) fn sync_sidebar_width(&mut self) {
        let expanded = self.sidebar_expanded && self.width >= 640.0;
        self.motion.was_sidebar_expanded = expanded;
        self.sidebar_width_anim = if expanded { SIDEBAR_EXPANDED_W } else { SIDEBAR_SQUASHED_W };
    }

    pub(super) fn dock_height(&self,mini:bool)->f32{
        if !self.model_available{0.}else if mini{DOCK_MINI_H}else{DOCK_H}
    }

    pub(super) fn dock_focused(&self) -> bool {
        self.window_focused && !self.runs.open && self.settings.is_none() && self.projects.selected.is_none() && !self.explorer.active && !self.notices.open && self.picker.is_none() && self.git_picker.is_none() && matches!(self.focus_target, FocusTarget::CommandDock)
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
            window_maximized:false,
            model_available: true,
            dock_result:None,
            model_loading: false,
            starting: HashMap::new(),
            queued_inputs: 0,
            bg_summarizing: false,
            anim_phase: 0.0,
            recalled_tools: Vec::new(),
            inline_banner: None,
            toast: None,
            agent_menu_open: false,
            agent_index: 0,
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
    layer.push_rounded_rect(
        x, y, w, 17.0, 5.0,
        rgba_hex(color, alpha * if active { 0.22 } else { 0.11 }),
        0.0, [0.0; 4],
    );
    layer.push_text(
        atlas, &text, x + (w - tw) * 0.5, text_y_centered(y, 17.0, 11.0),
        11.0, if active { TEXT_PRIMARY } else { color }, alpha, false, true, None,
    );
    w
}

// Stable codepoints in the bundled Sidekick Icons font (Lobe Icons).
pub(super) fn agent_mark(agent:AgentKind,ascii:bool)->Option<&'static str> {
    if ascii {return None;}
    Some(match agent.as_str(){
        "codex"=>"\u{f5000}", "claude"=>"\u{f5001}", "copilot"|"githubcopilot"=>"\u{f5002}",
        "cursor"=>"\u{f5003}", "opencode"=>"\u{f5004}", "agy"|"antigravity"=>"\u{f5005}",
        "grok"=>"\u{f5006}", "pi"=>"\u{f5007}", "devin"=>"\u{f5008}", _=>return None,
    })
}

pub(super) fn draw_agent_mark(layer:&mut DrawLayer,atlas:&mut GlyphAtlas,agent:AgentKind,ascii:bool,
    [x,mid]:[f32;2],size:f32,alpha:f32)->bool {
    let Some(mark)=agent_mark(agent,ascii) else{return false;};
    layer.push_text(atlas,mark,x,text_y_centered(mid-size,size*2.,size),size,agent_color(agent),alpha,false,false,None);
    true
}

pub(super) fn session_title(r: &nlsh_layout::PaneRecord) -> Option<&str> {
    let title = r.display_title();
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
    render_top_bar(&mut draw, atlas, layout, &snap, registry, ui, w, &mut hits);

    // 2. 左侧上下文侧边栏 (Squash / Expand 平滑动画宽度)
    let effective_expanded = ui.sidebar_expanded && w >= 640.0;
    let target_sidebar_w = if effective_expanded {
        SIDEBAR_EXPANDED_W
    } else {
        SIDEBAR_SQUASHED_W
    };
    let sidebar_w = if ui.sidebar_width_anim > 0.0 && w >= 640.0 {
        ui.sidebar_width_anim.clamp(SIDEBAR_SQUASHED_W, SIDEBAR_EXPANDED_W)
    } else {
        target_sidebar_w
    };
    let draw_expanded = sidebar_w >= (SIDEBAR_SQUASHED_W + SIDEBAR_EXPANDED_W) * 0.45;
    let ws = compute_workspace_rect(w, h, sidebar_w, dock_h);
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
    let target_ws = compute_workspace_rect(w, h, target_sidebar_w, dock_h);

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
    pane_render_items.sort_by_key(|(_, vis, is_focused)| (vis.z_boost > 0.01, *is_focused));

    let mut terminal_ime = None;
    for (pane_id, vis, is_focused) in pane_render_items {
        if is_focused && ui.motion.lifted.is_some() { continue; }
        let [px, py, pw, ph] = vis.rect;
        let focus_t = vis.focus_t;
        let appear_t = vis.appear_t;
        let slide_y = vis.stack_slide_y.clamp(-term_pad_y, term_pad_y);

        let rec = registry.get(pane_id);
        let agent = rec.map(|r| r.agent).unwrap_or(AgentKind::Shell);
        let edge_col = focus_edge_color(agent);

        // 面板底板：聚焦面板清晰边缘高亮 + 紧致外光晕 + Swap/Zoom Z轴悬浮投影
        {
            let bg_layer = draw.add_layer(None);
            if vis.z_boost > 0.01 {
                bg_layer.push_shadow(
                    px,
                    py,
                    pw,
                    ph,
                    PANE_RADIUS,
                    12.0 * vis.z_boost,
                    rgba_hex(0x000000, 0.34 * vis.z_boost),
                );
            }
            if focus_t > 0.02 {
                bg_layer.push_shadow(
                    px,
                    py,
                    pw,
                    ph,
                    PANE_RADIUS,
                    6.0,
                    rgba_hex(edge_col, 0.22 * focus_t * appear_t),
                );
            }
            bg_layer.push_rounded_rect(
                px,
                py,
                pw,
                ph,
                PANE_RADIUS,
                lerp_hex(BG_PANE_UNFOCUSED, BG_L1_FOCUSED, focus_t, appear_t),
                1.0 + 0.5 * focus_t,
                lerp_rgba(
                    rgba_hex(BORDER_SUBTLE, 0.65 * appear_t),
                    rgba_hex(edge_col, 0.92 * appear_t),
                    focus_t,
                ),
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
                    rgba_hex(if hover { BG_HOVER } else { BG_L2 }, 0.55 * appear_t));
                layer.push_rect(rect[0], y + FOLDED_H - 1., rect[2], 1., rgba_hex(BORDER_SUBTLE, appear_t));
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
        layer.push_rect(
            header_r[0],
            header_r[1],
            header_r[2],
            PANE_HEADER_H,
            lerp_rgba(
                rgba_hex(BG_L2, 0.24 * appear_t),
                rgba_hex(BG_L2, 0.42 * appear_t),
                focus_t,
            ),
        );
        if focus_t > 0.02 && (layout.zoomed.is_none() || position.is_some()) {
            let ind_w = ((pw - PANE_RADIUS * 2.4).max(16.0)) * (0.45 + 0.55 * focus_t);
            layer.push_rounded_rect(
                px + (pw - ind_w) * 0.5,
                header_y,
                ind_w,
                2.0,
                1.0,
                rgba_hex(edge_col, focus_t * appear_t),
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
            right_edge = render_pane_header_actions(
                layer,
                atlas,
                pane_id,
                header_y,
                right_edge,
                layout.zoomed == Some(pane_id),
                ui.hover_pos,
                &mut hits,
            );
        }

        if let Some(r) = rec {
            if r.activity != AgentActivity::Idle || pw >= 300.0 {
                let status_s = match r.activity {
                    AgentActivity::Idle if agent.is_agent() => "待输入",
                    AgentActivity::Error if agent == AgentKind::Shell => "命令失败",
                    _ => r.activity.zh_label(),
                };
                let sw = atlas.measure_text_width(status_s, 11.0, false);
                if right_edge - sw > px + 110.0 {
                    right_edge -= sw;
                    layer.push_text(
                        atlas,
                        status_s,
                        right_edge,
                        text_y_centered(header_y, PANE_HEADER_H, 11.0),
                        11.0,
                        if r.activity == AgentActivity::Idle { TEXT_MUTED } else { activity_color(r.activity) },
                        0.92 * appear_t,
                        false,
                        false,
                        None,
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
                let width = atlas.measure_text_width(&pos, 11., false);
                if right_edge - width > px + 90. {
                    right_edge -= width;
                    hits.push(HitRegion {
                        rect: [right_edge - 4., header_y, width + 8., PANE_HEADER_H],
                        target: HitTarget::PaneList(pane_id),
                    });
                    layer.push_text(atlas, &pos, right_edge, text_y_centered(header_y, PANE_HEADER_H, 11.),
                        11., ACCENT_NL, appear_t, false, false, None);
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
        let default_bg = [0x12, 0x15, 0x1D, 0xFF];
        let sf = atlas.scale_factor.max(1.0);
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
                layer.push_text(atlas, "启动中…", x+14., text_y_centered(y-12.,24.,12.),
                    12., TEXT_SECONDARY, alpha, false, false, None);
            }
        } else if let Some(grid) = grids.get(&pane_id) {
            let cw = atlas.mono_cell_w;
            let lh = atlas.mono_line_h;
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
                        layer.push_rect(cx, ry, cw, lh, rgba_u8(cell.bg, appear_t));
                    }
                    if let Some(((sr, sc), (er, ec))) = sel_range {
                        let ru = r as usize;
                        let cu = c as usize;
                        let in_sel = (ru > sr && ru < er)
                            || (ru == sr && ru == er && cu >= sc && cu <= ec)
                            || (ru == sr && ru < er && cu >= sc)
                            || (ru == er && ru > sr && cu <= ec);
                        if in_sel {
                            layer.push_rect(cx, ry, cw, lh, rgba_hex(SELECTION_BG, 0.28 * appear_t));
                        }
                    }
                    if cell.wide_spacer || cell.ch == ' ' || cell.ch == '\0' {
                        continue;
                    }
                    if let Some(pg) = atlas.mono_char_glyph(cell.ch, fsize, cell.bold, cell.italic) {
                        let col = if pg.entry.is_color {
                            [1.0, 1.0, 1.0, text_alpha]
                        } else {
                            rgba_u8(cell.fg, text_alpha)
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

            if grid.cursor_visible && grid.cursor_row < vis_rows && grid.cursor_col < vis_cols {
                let cur_x = body_x + grid.cursor_col as f32 * cw;
                let cur_y_px = body_y + grid.cursor_row as f32 * lh;
                let cursor_col = if matches!(ui.focus_target, FocusTarget::PaneTerminal(id) if id == pane_id)
                {
                    rgba_hex(agent_color(agent), 0.78 * appear_t)
                } else {
                    rgba_hex(TEXT_MUTED, 0.35 * appear_t)
                };
                layer.push_rect(cur_x, cur_y_px + 1.0, cw.max(2.0), lh - 2.0, cursor_col);
            }

            // 历史滚屏回底悬浮胶囊
            if grid.display_offset > 0 {
                let pill = format!("↓ 回到底部 (+{})", grid.display_offset);
                let pw_btn = atlas.measure_text_width(&pill, 11.0, false) + 18.0;
                let pr = [
                    (px + pw - pw_btn - 14.0).max(px + 8.0),
                    (bottom - 32.0).max(cur_y + 4.0),
                    pw_btn,
                    22.0,
                ];
                let hov = point_in_rect(ui.hover_pos, pr);
                layer.push_shadow(pr[0], pr[1], pr[2], pr[3], 6.0, 6.0, rgba_hex(0x000000, 0.45 * appear_t));
                layer.push_rounded_rect(
                    pr[0],
                    pr[1],
                    pr[2],
                    pr[3],
                    6.0,
                    rgba_hex(if hov { BG_HOVER } else { BG_L3 }, 0.96 * appear_t),
                    1.0,
                    rgba_hex(ACCENT_SPAWN, 0.85 * appear_t),
                );
                layer.push_text(
                    atlas,
                    &pill,
                    pr[0] + 9.0,
                    pr[1] + 4.0,
                    11.0,
                    ACCENT_SPAWN,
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
            if ui.focus_target == FocusTarget::PaneTerminal(pane_id) && ui.projects.editor.is_none() {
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
    }

    if let Some([x, y, w, h]) = ui.motion.lifted {
        let layer = draw.add_layer(None);
        let agent = registry.get(layout.focused).map(|r| r.agent).unwrap_or(AgentKind::Shell);
        let label = format!("{}   {}", layout.focused.0, friendly_agent_name(agent));
        layer.push_shadow(x, y, w, h, 8., 8., rgba_hex(0, 0.35));
        layer.push_rounded_rect(x, y, w, h, 8., rgba_hex(BG_L3, 1.), 1., rgba_hex(0x58A6FF, 0.85));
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
            if ui.dragging_divider || point_in_rect(ui.hover_pos, div_r) {
                match div.axis {
                    Axis::Vertical => {
                        div_layer.push_rect(
                            div_r[0] + (PANE_GAP - 2.0) * 0.5,
                            sy + 8.0,
                            2.0,
                            (sh - 16.0).max(8.0),
                            rgba_hex(ACCENT_SPAWN, 0.72),
                        );
                    }
                    Axis::Horizontal => {
                        div_layer.push_rect(
                            sx + 8.0,
                            div_r[1] + (PANE_GAP - 2.0) * 0.5,
                            (sw - 16.0).max(8.0),
                            2.0,
                            rgba_hex(ACCENT_SPAWN, 0.72),
                        );
                    }
                }
            }
            hits.push(HitRegion {
                rect: div_r,
                target: HitTarget::Divider {
                    path: div.path.clone(),
                    axis: div.axis,
                    split_rect: [sx, sy, sw, sh],
                },
            });
        }
    }

    // 状态和确认操作与输入共用一行，不参与工作区尺寸计算。
    let dock_y = h - dock_h;
    let dock_ime = render_command_dock(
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

    let mut ime_cursor_rect = terminal_ime.unwrap_or(dock_ime);
    // 5. 浮层：+ Agent 菜单 / 快捷键速查
    render_overlays(
        &mut draw,
        atlas,
        telemetry,
        ui,
        w,
        &mut hits,
    );

    if ui.explorer_overlay() {
        // 临时浏览目录时不改变用户的常驻侧栏偏好或底层 PTY 网格。
        hits.clear();
        let layer = draw.add_layer(None);
        layer.push_rect(0., 0., w, h, rgba_hex(0, 0.38));
        let mut overlay = sb_rect;
        overlay[2] = SIDEBAR_EXPANDED_W;
        render_sidebar(&mut draw, atlas, layout.focused, focused_rec, telemetry, ui,
            overlay, true, now_ms, &mut hits);
    } else if ui.projects.selected.is_some() || ui.projects.editor.is_some() {
        hits.clear();
        super::project_ui::render(&mut draw, atlas, ui, &mut hits, &mut ime_cursor_rect);
    } else if let Some(p) = &ui.git_picker {
        hits.clear();
        super::git::render(&mut draw, atlas, ui, p, &mut hits);
    } else if let Some(selected) = &ui.picker {
        hits.clear();
        super::picker::render(&mut draw, atlas, registry, ui, layout, selected, &mut hits);
    } else {
        super::notices::render(&mut draw, atlas, ui, &mut hits, now_ms);
        if let Some((msg, accent, until)) = &ui.toast {
            if now_ms < *until && !ui.notices.open && !ui.help_overlay_open && !ui.agent_menu_open {
                let width = (atlas.measure_text_width(msg, 12., false) + 40.).clamp(160., 420.).min(w - 28.);
                let x = w - width - 14.;
                let y = TOP_BAR_H + if ui.notices.popup_until > now_ms { 84. } else { PANE_HEADER_H + 14. };
                let layer = draw.add_layer(None);
                layer.push_shadow(x, y, width, 42., 9., 10., rgba_hex(0, 0.36));
                layer.push_rounded_rect(x, y, width, 42., 9., rgba_hex(BG_L2, 0.99), 1., rgba_hex(BORDER_STRONG, 1.));
                layer.push_rect(x + 12., y + 12., 3., 18., rgba_hex(*accent, 1.));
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
    if ui.runs.open {
        hits.clear();
        super::controller::runner::render(&mut draw, atlas, ui, layout, &mut hits);
    }
    super::file_ops::render(&mut draw, atlas, ui, &mut hits, &mut ime_cursor_rect);
    super::menu::render(layout,&mut draw, atlas, ui, &mut hits);
    CockpitLayoutOut {
        draw_list: draw,
        hits,
        ime_cursor_rect,
        pane_grid_sizes,
        pane_body_rects,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_top_bar(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    layout: &LayoutTree,
    snap: &LayoutSnapshot,
    registry: &PaneRegistry,
    ui: &UiState,
    w: f32,
    hits: &mut Vec<HitRegion>,
) {
    let layer = draw.add_layer(None);
    layer.push_rect(0.0, 0.0, w, TOP_BAR_H, rgba_hex(BG_L0, 1.0));
    layer.push_rect(0.0, TOP_BAR_H - 1.0, w, 1.0, rgba_hex(BORDER_SUBTLE, 0.55));

    let mut rx=super::chrome::draw(layer,atlas,ui,w);
    if ui.model_loading && w > 560. {
        let label = "AI 加载中";
        rx -= atlas.measure_text_width(label, 11., false) + 10.;
        layer.push_text(atlas,label,rx,text_y_centered(0.,TOP_BAR_H,11.),11.,TEXT_SECONDARY,1.,false,false,None);
    }
    let btn_h = 24.0;
    let btn_y = (TOP_BAR_H - btn_h) * 0.5;
    let help_r = [rx - 24.0, btn_y, 24.0, btn_h];
    let help_hov = point_in_rect(ui.hover_pos, help_r);
    if ui.help_overlay_open || help_hov {
        layer.push_rounded_rect(
            help_r[0],
            help_r[1],
            help_r[2],
            help_r[3],
            6.0,
            rgba_hex(if ui.help_overlay_open { BG_L2 } else { BG_HOVER }, 1.0),
            0.0,
            [0.0; 4],
        );
    }
    let qw = atlas.measure_text_width_bold("?", 12.0, false, true);
    layer.push_text(
        atlas,
        "?",
        help_r[0] + (help_r[2] - qw) * 0.5,
        text_y_centered(btn_y, btn_h, 12.0),
        12.0,
        if ui.help_overlay_open {
            ACCENT_SPAWN
        } else if help_hov {
            TEXT_PRIMARY
        } else {
            TEXT_MUTED
        },
        1.0,
        false,
        true,
        None,
    );
    hits.push(HitRegion {
        rect: help_r,
        target: HitTarget::HelpToggle,
    });
    rx = help_r[0] - 6.0;
    if w >= 455. {
        rx -= 42.;
        let rect = [rx, btn_y, 42., btn_h];
        let color = if point_in_rect(ui.hover_pos, rect) { TEXT_PRIMARY } else { TEXT_MUTED };
        layer.push_text(atlas, "设置", rx+8., text_y_centered(btn_y,btn_h,11.5),11.5,color,1.,false,false,None);
        hits.push(HitRegion {rect, target: HitTarget::Settings});
    }
    let unread = ui.notices.count();
    let label = if unread > 0 { format!("通知 {unread}") }
        else if ui.notices.muted { "免打扰".into() } else { "通知".into() };
    let width = atlas.measure_text_width(&label, 11.5, false) + 16.;
    rx -= width;
    let rect = [rx, btn_y, width, btn_h];
    let tint = if unread > 0 { ACCENT_BASH } else if point_in_rect(ui.hover_pos, rect) {
        TEXT_PRIMARY
    } else { TEXT_MUTED };
    layer.push_text(atlas, &label, rx + 8., text_y_centered(btn_y, btn_h, 11.5),
        11.5, tint, 1., false, false, None);
    hits.push(HitRegion { rect, target: HitTarget::NoticeToggle });

    let locked = ui.locked_panes.contains(&layout.focused);
    for (text, target, active) in [
        (if locked { "解锁" } else { "锁键" }, HitTarget::ShortcutLock, locked),
        ("+", HitTarget::AgentMenuBtn, ui.agent_menu_open),
    ] {
        let plus = matches!(target, HitTarget::AgentMenuBtn);
        if !plus && rx < 150. {continue;}
        let width = if plus { 28. } else { atlas.measure_text_width(text, 11.5, false) + 16. };
        if rx < width + 48. { continue; }
        rx -= width + 3.;
        let rect = [rx, btn_y, width, btn_h];
        let hover = point_in_rect(ui.hover_pos, rect);
        let color = if active { ACCENT_BASH } else if hover { TEXT_PRIMARY } else { TEXT_SECONDARY };
        if hover || active {
            layer.push_rounded_rect(rx,btn_y,width,btn_h,6.,rgba_hex(color,0.12),0.,[0.;4]);
        }
        if plus {
            let (cx, cy) = (rx + width * 0.5, btn_y + btn_h * 0.5);
            for (w,h) in [(12., 1.6), (1.6, 12.)] {
                layer.push_rounded_rect(cx-w/2.,cy-h/2.,w,h,0.8,rgba_hex(color,1.),0.,[0.;4]);
            }
        } else {
            layer.push_text(atlas,text,rx+8.,text_y_centered(btn_y,btn_h,11.5),11.5,color,1.,false,false,None);
        }
        hits.push(HitRegion {rect,target});
    }

    layout_history::buttons(layer, atlas, layout, ui, hits, &mut rx);

    // 左侧：侧边栏折叠/展开按钮 + 极简面板页签（无框、去上下文与冗余摘要）
    let sb_btn = [10.0, btn_y, 24.0, btn_h];
    let sb_hov = point_in_rect(ui.hover_pos, sb_btn);
    if sb_hov || ui.sidebar_expanded {
        layer.push_rounded_rect(
            sb_btn[0],
            sb_btn[1],
            sb_btn[2],
            sb_btn[3],
            6.0,
            rgba_hex(if sb_hov { BG_HOVER } else { BG_L1 }, 1.0),
            0.0,
            [0.0; 4],
        );
    }
    let ic_col = if sb_hov { TEXT_PRIMARY } else { TEXT_SECONDARY };
    layer.push_rounded_rect(
        sb_btn[0] + 6.0,
        sb_btn[1] + 7.0,
        12.0,
        10.0,
        2.0,
        [0.0; 4],
        1.1,
        rgba_hex(ic_col, 0.9),
    );
    if ui.sidebar_expanded {
        layer.push_rect(
            sb_btn[0] + 7.0,
            sb_btn[1] + 8.0,
            3.5,
            8.0,
            rgba_hex(ACCENT_PRIMARY, 0.45),
        );
    }
    layer.push_rect(
        sb_btn[0] + 10.5,
        sb_btn[1] + 7.0,
        1.0,
        10.0,
        rgba_hex(ic_col, 0.9),
    );
    hits.push(HitRegion {
        rect: sb_btn,
        target: HitTarget::SidebarToggle,
    });

    let mut lx = 40.0;
    if rx > 200. {
        let mut project = ui.projects.current.clone();
        while atlas.measure_text_width_bold(&project, 11.5, false, true) > 106. { project.pop(); }
        if project != ui.projects.current { project.push('…'); }
        let label = format!("{project}  ▾");
        let pw = atlas.measure_text_width_bold(&label, 11.5, false, true) + 20.;
        let rect = [lx, btn_y, pw, btn_h];
        layer.push_rounded_rect(lx, btn_y, pw, btn_h, 6., rgba_hex(ACCENT_PRIMARY,
            if point_in_rect(ui.hover_pos, rect) { 0.21 } else { 0.10 }), 0., [0.;4]);
        layer.push_text(atlas, &label, lx + 10., text_y_centered(btn_y, btn_h, 11.5),
            11.5, ACCENT_PRIMARY, 1., false, true, None);
        hits.push(HitRegion { rect, target: HitTarget::Projects });
        lx += pw + 8.;
    }
    let cwd = ui.explorer.directory.as_deref()
        .or_else(|| registry.get(layout.focused).map(|rec|rec.cwd.as_str()));
    if cwd.is_some_and(|cwd|ui.runs.matches(cwd, &ui.projects.current)) {
        super::controller::runner::toolbar(layer, atlas, ui, layout, hits, &mut lx, rx);
    }
    let max_lx = rx - 42.;
    if let Some(id) = layout.zoomed {
        let label = "还原布局";
        let width = atlas.measure_text_width(label, 11.5, false) + 16.;
        if lx + width <= max_lx {
            let rect = [lx, btn_y, width, btn_h];
            let color = if point_in_rect(ui.hover_pos, rect) { TEXT_PRIMARY } else { TEXT_MUTED };
            layer.push_text(atlas, label, lx + 8., text_y_centered(btn_y, btn_h, 11.5),
                11.5, color, 1., false, false, None);
            hits.push(HitRegion { rect, target: HitTarget::PaneZoom(id) });
            lx += width + 8.;
        }
        // A zoomed stack keeps its own rows. The workspace's other panes
        // remain accessible from the toolbar instead of displacing a row.
        if snap.stack_bars.iter().any(|s| s.panes.contains(&id) && s.panes.len() < snap.all_rects.len()) {
            zoom_tabs::render(layer, atlas, ui, registry, zoom_tabs::global_ids(snap),
                id, [lx, 0., max_lx - lx, TOP_BAR_H], 1., hits);
        }
        return;
    }
    if let Some(&first) = layout.hidden.last() {
        let label = format!("后台 {}", layout.hidden.len());
        let width = atlas.measure_text_width(&label, 11.5, false) + 16.;
        if lx + width <= max_lx {
            let rect = [lx, btn_y, width, btn_h];
            let color = if point_in_rect(ui.hover_pos, rect) { TEXT_PRIMARY } else { TEXT_MUTED };
            layer.push_text(atlas, &label, lx+8., text_y_centered(btn_y, btn_h, 11.5),
                11.5, color, 1., false, false, None);
            hits.push(HitRegion { rect, target: HitTarget::PaneList(first) });
            lx += width + 4.;
        }
    }
    for rec in registry.sorted_top(32, layout.focused).into_iter()
        .filter(|r| !layout.hidden.contains(&r.id)).take(6) {
        let is_focus = rec.id == layout.focused;
        let label = friendly_agent_name(rec.agent);
        let badge_w = badge_width(rec.id);
        let tw = if agent_mark(rec.agent,ui.ascii_icons).is_some() {14.} else {atlas.measure_text_width_bold(label, 11.5, false, is_focus)};
        let pw = (tw + badge_w + 29.0).min(170.0);
        if lx + pw > max_lx {
            break;
        }
        let r = [lx, btn_y, pw, btn_h];
        let hov = point_in_rect(ui.hover_pos, r);
        if is_focus || hov {
            layer.push_rounded_rect(
                r[0],
                r[1],
                r[2],
                r[3],
                6.0,
                rgba_hex(if is_focus { BG_L2 } else { BG_HOVER }, if is_focus { 1.0 } else { 0.55 }),
                0.0,
                [0.0; 4],
            );
        }
        if is_focus {
            let line_w = (r[2] - 18.0).max(10.0);
            layer.push_rounded_rect(
                r[0] + (r[2] - line_w) * 0.5,
                r[1] + r[3] - 2.0,
                line_w,
                1.5,
                0.75,
                rgba_hex(agent_color(rec.agent), 0.95),
                0.0,
                [0.0; 4],
            );
        }
        if ui.notices.unread(rec.id) {
            layer.push_rounded_rect(r[0] + 4.5, btn_y + (btn_h - 10.) * 0.5, 10., 10., 5.,
                rgba_hex(ACCENT_BASH, 0.2), 1., rgba_hex(ACCENT_BASH, 1.));
        }
        let dot_col = if rec.activity != AgentActivity::Idle {
            rgba_hex(activity_color(rec.activity), 0.95)
        } else {
            rgba_hex(TEXT_MUTED, 0.45)
        };
        layer.push_rounded_rect(
            r[0] + 7.0,
            btn_y + (btn_h - 5.0) * 0.5,
            5.0,
            5.0,
            2.5,
            dot_col,
            0.0,
            [0.0; 4],
        );
        pane_badge(
            layer, atlas, rec.id, [r[0] + 16.0, btn_y + btn_h * 0.5],
            focus_edge_color(rec.agent), is_focus, 1.0,
        );
        if !draw_agent_mark(layer,atlas,rec.agent,ui.ascii_icons,[r[0]+21.+badge_w,btn_y+btn_h*0.5],14.,1.) {
            layer.push_text(
                atlas,
                label,
                r[0] + 21.0 + badge_w,
                text_y_centered(btn_y, btn_h, 11.5),
                11.5,
                if is_focus {
                    TEXT_PRIMARY
                } else if hov {
                    TEXT_SECONDARY
                } else {
                    TEXT_MUTED
                },
                1.0,
                false,
                is_focus,
                Some(pw - badge_w - 25.0),
            );
        }
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::TopPanePill(rec.id),
        });
        lx += pw + 4.0;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_pane_header_actions(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    pane_id: PaneId,
    cur_y: f32,
    mut right_edge: f32,
    is_zoomed: bool,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Vec<HitRegion>,
) -> f32 {
    let btn_sz = 20.0;
    let btn_y = cur_y + (PANE_HEADER_H - btn_sz) * 0.5;

    // 1. 关闭按钮 ×（默认完全透明无边框，悬停柔红）
    {
        right_edge -= btn_sz;
        let r = [right_edge, btn_y, btn_sz, btn_sz];
        let hov = point_in_rect(hover_pos, r);
        if hov {
            layer.push_rounded_rect(
                r[0],
                r[1],
                r[2],
                r[3],
                5.0,
                rgba_hex(STATUS_RED, 0.18),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_text(
            atlas,
            "×",
            r[0] + 6.0,
            btn_y + 2.5,
            13.0,
            if hov { STATUS_RED } else { TEXT_MUTED },
            if hov { 1.0 } else { 0.72 },
            false,
            true,
            None,
        );
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::PaneClose(pane_id),
        });
        right_edge -= 3.0;
    }

    // 2. 右分屏矢量图标
    right_edge -= btn_sz;
    {
        let r = [right_edge, btn_y, btn_sz, btn_sz];
        let hov = point_in_rect(hover_pos, r);
        let col = if hov { ACCENT_SPAWN } else { TEXT_MUTED };
        let alpha = if hov { 0.95 } else { 0.72 };
        if hov {
            layer.push_rounded_rect(
                r[0],
                r[1],
                r[2],
                r[3],
                5.0,
                rgba_hex(BG_HOVER, 0.8),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_rounded_rect(
            r[0] + 4.5,
            r[1] + 5.5,
            11.0,
            9.0,
            1.5,
            [0.0; 4],
            1.1,
            rgba_hex(col, alpha),
        );
        layer.push_rect(r[0] + 9.5, r[1] + 5.5, 1.0, 9.0, rgba_hex(col, alpha));
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::PaneSplitRight(pane_id),
        });
        right_edge -= 3.0;
    }

    // 3. 缩放矢量图标（Zoom 框）
    right_edge -= btn_sz;
    {
        let r = [right_edge, btn_y, btn_sz, btn_sz];
        let hov = point_in_rect(hover_pos, r);
        let col = if is_zoomed {
            ACCENT_NL
        } else if hov {
            TEXT_PRIMARY
        } else {
            TEXT_MUTED
        };
        let alpha = if hov || is_zoomed { 0.95 } else { 0.72 };
        if hov || is_zoomed {
            layer.push_rounded_rect(
                r[0],
                r[1],
                r[2],
                r[3],
                5.0,
                rgba_hex(BG_HOVER, 0.75),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_rounded_rect(
            r[0] + 5.0,
            r[1] + 5.0,
            10.0,
            10.0,
            1.5,
            [0.0; 4],
            1.15,
            rgba_hex(col, alpha),
        );
        if is_zoomed {
            layer.push_rounded_rect(
                r[0] + 7.5,
                r[1] + 7.5,
                5.0,
                5.0,
                1.0,
                rgba_hex(col, 0.9),
                0.0,
                [0.0; 4],
            );
        }
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::PaneZoom(pane_id),
        });
        right_edge -= 8.0;
    }

    right_edge
}

#[allow(clippy::too_many_arguments)]
fn render_command_dock(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    layout: &LayoutTree,
    focused_rec: Option<&nlsh_layout::PaneRecord>,
    ui: &UiState,
    is_tui_sleep: bool,
    dock_y: f32,
    dock_h: f32,
    w: f32,
    hits: &mut Vec<HitRegion>,
) -> [f32; 4] {
    let mut ime_cursor_rect = [80.0, dock_y + 14.0, 2.0, 20.0];
    if !ui.model_available {
        if ui.inline_banner.is_some() {
            // No command dock. Keep manual close confirmation clickable over the workspace.
            let layer = draw.add_layer(None);
            let width = (w - 24.).clamp(0., 560.);
            let y = TOP_BAR_H + 132.;
            layer.push_rounded_rect(w-width-12., y, width, 34., 8., rgba_hex(BG_L2, 1.),
                1., rgba_hex(BORDER_STRONG, 1.));
            super::dock_status::tail(layer, atlas, ui, hits, w-20., y+17., width-16.);
        } else if ui.hints.visible.is_some() {
            let layer=draw.add_layer(None);
            layer.push_rect(0.,dock_y-32.,w,32.,rgba_hex(BG_L0,0.98));
            dock_hint(layer,atlas,ui,0,[12.,dock_y-32.,w-24.,32.]);
        }
        return ime_cursor_rect;
    }
    let layer = draw.add_layer(None);
    layer.push_rect(0.0, dock_y, w, dock_h, rgba_hex(BG_L0, 1.0));

    if super::menu::Menu::current(ui).is_some() {return ime_cursor_rect;}
    hits.push(HitRegion {
        rect: [0.0, dock_y, w, dock_h],
        target: HitTarget::DockArea,
    });

    if is_tui_sleep {
        let rec_ag = focused_rec.map(|r| r.agent.as_str()).unwrap_or("tui");
        let rec_col = focused_rec
            .map(|r| agent_color(r.agent))
            .unwrap_or(ACCENT_SPAWN);
        layer.push_rounded_rect(
            PANE_GAP,
            dock_y + (dock_h - 6.0) * 0.5,
            6.0,
            6.0,
            3.0,
            rgba_hex(rec_col, 0.9),
            0.0,
            [0.0; 4],
        );
        let status = super::dock_status::tail(layer, atlas, ui, hits, w-PANE_GAP-8.,
            dock_y+dock_h/2., w-62.);
        let available = (w - (status + 40.).max(170.)).max(0.);
        let locked = ui.locked_panes.contains(&layout.focused);
        let first = layer.glyphs.len();
        let msg = if locked {
            format!("快捷键已锁定 · {} ({})", layout.focused, rec_ag)
        } else {
            format!("终端输入 · {} ({})", layout.focused, rec_ag)
        };
        layer.push_text(
            atlas,
            &msg,
            PANE_GAP + 12.0,
            text_y_centered(dock_y, dock_h, 11.5),
            11.5,
            TEXT_MUTED,
            1.0,
            false,
            false,
            Some(available),
        );
        dock_hint(layer, atlas, ui, first, [PANE_GAP + 12., dock_y, available, dock_h]);
        if status > 0. {return ime_cursor_rect;}
        let wake_lbl = if locked { "Alt+M 解锁" } else { "Alt+Space 唤醒" };
        let ww = atlas.measure_text_width(wake_lbl, 11.0, false) + 16.0;
        let wr = [w - ww - PANE_GAP, dock_y + PANE_GAP, ww, 22.0];
        if locked { hits.push(HitRegion { rect: wr, target: HitTarget::ShortcutLock }); }
        layer.push_rounded_rect(
            wr[0],
            wr[1],
            wr[2],
            wr[3],
            6.0,
            rgba_hex(BG_L2, 1.0),
            0.0,
            [0.0; 4],
        );
        layer.push_text(
            atlas,
            wake_lbl,
            wr[0] + 8.0,
            text_y_centered(wr[1], wr[3], 11.0),
            11.0,
            TEXT_SECONDARY,
            1.0,
            false,
            false,
            None,
        );
        return ime_cursor_rect;
    }

    // 一体化圆角命令行框
    let bar_x = PANE_GAP;
    let bar_y = dock_y + PANE_GAP;
    let bar_w = w - 2.0 * PANE_GAP;
    let bar_h = dock_h - 2.0 * PANE_GAP;
    let dock_focused = ui.dock_focused();

    let (mode_col, mode_lbl) = match ui.input_mode {
        InputMode::Auto => match ui.live_route_hint {
            None => (TEXT_SECONDARY, "Auto"),
            Some(LiveRouteHint::Bash) => (ACCENT_BASH, "Auto·Sh"),
            Some(LiveRouteHint::Nl) => (ACCENT_NL, "Auto·AI"),
            Some(LiveRouteHint::Spawn) => (ACCENT_SPAWN, "Auto·Agent"),
        },
        InputMode::ForceBash => (ACCENT_BASH, "Bash"),
        InputMode::ForceNl => (ACCENT_NL, "AI"),
    };

    let mode_col = if dock_focused { mode_col } else { TEXT_MUTED };
    if dock_focused {
        layer.push_shadow(bar_x, bar_y, bar_w, bar_h, 10.0, 5.0, rgba_hex(ACCENT_PRIMARY, 0.18));
    }
    layer.push_rounded_rect(
        bar_x,
        bar_y,
        bar_w,
        bar_h,
        10.0,
        rgba_hex(BG_L1, 1.0),
        if dock_focused { 1.5 } else { 1.0 },
        rgba_hex(
            if dock_focused { ACCENT_PRIMARY } else { BORDER_SUBTLE },
            if dock_focused { 0.90 } else { 0.72 },
        ),
    );

    // 框内左侧：嵌入模式芯片 + 轻量目标标识 + 细竖线
    let mut dx = bar_x + 8.0;
    let chip_h = 24.0;
    let chip_y = bar_y + (bar_h - chip_h) * 0.5;
    let lw = atlas.measure_text_width_bold(mode_lbl, 11.0, false, true);
    let mode_w = (lw + 16.0).max(48.0);
    let mode_r = [dx, chip_y, mode_w, chip_h];
    let mode_hov = point_in_rect(ui.hover_pos, mode_r);
    layer.push_rounded_rect(
        mode_r[0],
        mode_r[1],
        mode_r[2],
        mode_r[3],
        6.0,
        rgba_hex(mode_col, if mode_hov { 0.22 } else { 0.13 }),
        0.0,
        [0.0; 4],
    );
    layer.push_text(
        atlas,
        mode_lbl,
        dx + (mode_w - lw) * 0.5,
        text_y_centered(chip_y, chip_h, 11.0),
        11.0,
        mode_col,
        1.0,
        false,
        true,
        None,
    );
    hits.push(HitRegion {
        rect: mode_r,
        target: HitTarget::ModePill,
    });
    dx += mode_w + 8.0;

    let agent = focused_rec.map_or(AgentKind::Shell, |r| r.agent);
    dx += pane_badge(
        layer, atlas, layout.focused, [dx, bar_y + bar_h * 0.5],
        if dock_focused { focus_edge_color(agent) } else { TEXT_MUTED }, dock_focused, 1.0,
    ) + 9.0;
    layer.push_rect(
        dx,
        bar_y + 11.0,
        1.0,
        16.0,
        rgba_hex(BORDER_SUBTLE, 0.85),
    );
    dx += 10.0;

    let right = bar_x + bar_w - 14.;
    let result_w = super::dock_status::tail(layer, atlas, ui, hits, right,
        bar_y + bar_h / 2., (right - dx - 36.).max(0.));
    let input_avail = (bar_x + bar_w - dx - 12.0-result_w).max(12.0);
    let text_x = dx;
    let text_y = text_y_centered(bar_y, bar_h, 13.5);
    let byte_pos = ui.dock_cursor_byte.min(ui.dock_text.len());
    let before = &ui.dock_text[..byte_pos];
    let after = &ui.dock_text[byte_pos..];
    // Keep long drafts and IME composition inside the space before the result.
    let layer = draw.add_layer(Some([
        (text_x-4.).max(0.) as u32, bar_y as u32, (input_avail+4.).ceil() as u32, bar_h as u32,
    ]));
    let first = layer.glyphs.len();
    let preedit_str = ui
        .ime_preedit
        .as_ref()
        .filter(|_| dock_focused && ui.projects.editor.is_none())
        .map(|(s, _)| s.as_str())
        .unwrap_or("");

    if ui.dock_text.is_empty() && preedit_str.is_empty() {
        layer.push_text(
            atlas,
            if input_avail < 70. { "" } else { "输入指令…" },
            text_x,
            text_y_centered(bar_y, bar_h, 12.0),
            12.0,
            TEXT_MUTED,
            0.8,
            false,
            false,
            Some(input_avail),
        );
        if dock_focused {
            layer.push_rect(text_x - 3.0, text_y, 2.0, 18.0, rgba_hex(ACCENT_PRIMARY, 1.0));
        }
        ime_cursor_rect = [text_x, text_y, 2.0, 18.0];
    } else {
        let mut cx = text_x;
        if !before.is_empty() {
            let bw = layer.push_text(
                atlas,
                before,
                cx,
                text_y,
                13.5,
                TEXT_PRIMARY,
                1.0,
                true,
                false,
                None,
            );
            cx += bw;
        }
        if !preedit_str.is_empty() {
            let pw = layer.push_text(
                atlas,
                preedit_str,
                cx,
                text_y,
                13.5,
                ACCENT_SPAWN,
                1.0,
                true,
                false,
                None,
            );
            layer.push_rect(
                cx,
                text_y + 17.5,
                pw.max(4.0),
                1.5,
                rgba_hex(ACCENT_SPAWN, 1.0),
            );
            cx += pw;
        }
        let overflow=(cx+3.-text_x-input_avail).max(0.);
        if overflow>0. {
            for g in &mut layer.glyphs { g.rect[0]-=overflow; }
            for r in &mut layer.rects { r.rect[0]-=overflow; }
            cx-=overflow;
        }
        if dock_focused {
            layer.push_rect(cx, text_y, 2.0, 18.0, rgba_hex(ACCENT_PRIMARY, 1.0));
        }
        ime_cursor_rect = [cx, text_y, 2.0, 18.0];
        if !after.is_empty() {
            layer.push_text(
                atlas,
                after,
                cx + 2.0,
                text_y,
                13.5,
                TEXT_PRIMARY,
                1.0,
                true,
                false,
                Some((text_x + input_avail - cx).max(0.0)),
            );
        }
    }

    if !dock_focused {
        dock_hint(layer, atlas, ui, first, [text_x, bar_y, input_avail, bar_h]);
    }
    if let Some((pre, Some((pos, _)))) = &ui.ime_preedit {
        if dock_focused {
            ime_cursor_rect[0] -= atlas.measure_text_width(pre.get(*pos..).unwrap_or(""), 13.5, true);
        }
    }
    ime_cursor_rect[0] = ime_cursor_rect[0].clamp(text_x, text_x + input_avail - 2.);
    ime_cursor_rect
}

fn dock_hint(layer: &mut DrawLayer, atlas: &mut GlyphAtlas, ui: &UiState, first: usize, rect: [f32;4]) {
    let Some(prefix) = ui.hints.visible else {return};
    let [x,y,w,h] = rect;
    if w < 48. || !matches!(ui.focus_target, FocusTarget::PaneTerminal(_)) {return;}
    let alpha = ui.hints.opacity;
    for glyph in &mut layer.glyphs[first..] { glyph.color[3] *= (1. - alpha * 2.).max(0.); }
    if alpha > 0.5 {
        let narrow = atlas.measure_text_width(prefix.text(false), 11.5, false) > w;
        layer.push_text(atlas, prefix.text(narrow), x, text_y_centered(y,h,11.5), 11.5,
            TEXT_MUTED, (alpha * 2. - 1.) * 0.95, false, false, Some(w));
    }
}

#[allow(clippy::too_many_arguments)]
fn render_overlays(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    telemetry: &TelemetrySnapshot,
    ui: &UiState,

    w: f32,
    hits: &mut Vec<HitRegion>,
) {

    if ui.agent_menu_open {
        let items = &ui.agent_choices;
        let mw = (w - 32.).clamp(240., 316.);
        let row_h = 36.;
        let top_seg_h = 80.;
        let visible = items.len().min(((ui.height - 144.) / row_h).clamp(1., 9.) as usize);
        let start = ui.agent_index.saturating_sub(visible / 2).min(items.len() - visible);
        let mh = top_seg_h + visible as f32 * row_h + 12. + super::menu::FOOTER;
        let mx = ((w - mw) * 0.5).round();
        let my = ((ui.height - mh) * 0.5 + ui.menu_motion.rise).round();
        let layer = draw.add_layer(None);
        layer.push_rect(0.,0.,w,ui.height,rgba_hex(0,0.46));
        layer.push_shadow(mx, my, mw, mh, 10.0, 12.0, rgba_hex(0x000000, 0.5));
        layer.push_rounded_rect(
            mx,
            my,
            mw,
            mh,
            10.0,
            rgba_hex(BG_L3, 0.99),
            1.0,
            rgba_hex(BORDER_STRONG, 1.0),
        );
        hits.push(HitRegion {
            rect: [mx, my, mw, mh],
            target: HitTarget::AgentMenuOverlay,
        });

        layer.push_text(atlas,"新建面板",mx+16.,my+12.,14.,TEXT_PRIMARY,1.,false,true,None);
        let track_r = [mx + 8.0, my + 42.0, mw - 16.0, 28.0];
        layer.push_rounded_rect(
            track_r[0],
            track_r[1],
            track_r[2],
            track_r[3],
            7.0,
            rgba_hex(BG_L1, 1.0),
            0.0,
            [0.0; 4],
        );
        let modes = AgentLaunchPlacement::MODES;
        let seg_pad = 3.0;
        let n = modes.len() as f32;
        let seg_w = (track_r[2] - seg_pad * 2.0 - (n - 1.0) * 2.0) / n;
        for (i, m) in modes.iter().enumerate() {
            let sr = [
                track_r[0] + seg_pad + i as f32 * (seg_w + 2.0),
                track_r[1] + seg_pad,
                seg_w,
                track_r[3] - seg_pad * 2.0,
            ];
            let active = ui.agent_placement == *m;
            let hov = point_in_rect(ui.hover_pos, sr);
            if hov && !active {
                layer.push_rounded_rect(
                    sr[0],
                    sr[1],
                    sr[2],
                    sr[3],
                    5.0,
                    rgba_hex(BG_L2, 1.0),
                    0.0,
                    [0.0; 4],
                );
            }
            if active {
                let left = track_r[0]+seg_pad+ui.menu_motion.column(i)*(seg_w+2.);
                layer.push_rounded_rect(left,sr[1],sr[2],sr[3],5.,rgba_hex(BG_HOVER,1.),0.,[0.;4]);
            }
            let lw = atlas.measure_text_width_bold(m.label(), 11.0, false, active);
            layer.push_text(
                atlas,
                m.label(),
                sr[0] + (sr[2] - lw) * 0.5,
                text_y_centered(sr[1], sr[3], 11.0),
                11.0,
                if active { TEXT_PRIMARY } else { TEXT_MUTED },
                1.0,
                false,
                active,
                None,
            );
            hits.push(HitRegion {
                rect: sr,
                target: HitTarget::AgentPlacementMode(*m),
            });
        }
        layer.push_rect(
            mx + 10.0,
            my + top_seg_h - 1.0,
            mw - 20.0,
            1.0,
            rgba_hex(BORDER_SUBTLE, 0.7),
        );

        for (i, ag) in items.iter().skip(start).take(visible).enumerate() {
            let ry = my + top_seg_h + 4.0 + i as f32 * row_h;
            let rr = [mx + 6.0, ry, mw - 12.0, row_h - 2.0];
            let hov = point_in_rect(ui.hover_pos, rr);
            let selected = start + i == ui.agent_index;
            if hov || selected {
                layer.push_rounded_rect(
                    rr[0],
                    rr[1] + if selected {ui.menu_motion.offset(ui.agent_index,i,visible,row_h)} else {0.},
                    rr[2],
                    rr[3],
                    6.0,
                    if selected { rgba_hex(ACCENT_PRIMARY, 0.18) } else { rgba_hex(BG_HOVER, 1.0) },
                    0.0,
                    [0.0; 4],
                );
            }
            let mid = rr[0] + rr[2]*0.5;
            if !draw_agent_mark(layer,atlas,*ag,ui.ascii_icons,[mid-9.,ry+rr[3]*0.5],18.,1.) {
                let tw = atlas.measure_text_width_bold(friendly_agent_name(*ag),12.,false,true).min(mw-122.);
                layer.push_text(atlas, friendly_agent_name(*ag), mid-tw*0.5,
                    text_y_centered(ry,rr[3],12.),12.,TEXT_PRIMARY,1.,false,true,Some(mw-122.));
            }
            let right_note = if *ag == AgentKind::Shell && ui.agent_placement == AgentLaunchPlacement::Current {
                "复用或堆叠".to_string()
            } else if let Some(q) = telemetry.quotas.get(ag) {
                q.windows
                    .first()
                    .map(|win| format!("{} {}%", win.label, win.used_percent))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            if !right_note.is_empty() {
                let nw = atlas.measure_text_width(&right_note, 10.5, false).min(rr[2]*0.5-43.);
                layer.push_text(
                    atlas,
                    &right_note,
                    rr[0] + rr[2] - nw - 10.0,
                    text_y_centered(ry, rr[3], 10.5),
                    10.5,
                    TEXT_MUTED,
                    1.0,
                    false,
                    false,
                    Some(nw),
                );
            }
            hits.push(HitRegion {
                rect: rr,
                target: HitTarget::SpawnAgent(*ag),
            });
        }
        super::menu::footer(layer, atlas, ui, hits, [mx, my + mh, mw]);
    }

    // 快捷键速查浮层 (F1 / Alt+?)
    if ui.help_overlay_open {
        let hw = 472.0_f32.min(w - 28.0);
        let hx = (w - hw - 12.0).max(12.0);
        let hy = TOP_BAR_H + 8.0;
        let lines = [
            ("Alt+Space", if ui.model_available {"指令栏与终端切换，Esc 保留草稿"} else {"打开模型设置"}),
            ("Alt+h/j/k/l", "聚焦左、下、上、右面板"),
            ("Alt+Shift+h/j/k/l", "与相邻格换位，保持当前布局"),
            ("Alt+P / 1–9", "面板列表 / 按当前工程面板编号跳转"),
            ("列表 · r / f / h", "重命名 / 分支 / 交接给其他 Agent"),
            ("F2 / Alt+Shift+F", "重命名当前面板 / 创建分支"),
            ("Alt+A / T", "新建面板 / 新建堆叠，h/l 选位置"),
            ("Alt+[ / ]", "上一层 / 下一层"),
            ("Alt+, / . / 0", "上一布局 / 下一布局 / 恢复递进分屏"),
            ("Alt+Z", "放大当前面板或还原"),
            ("Alt+U / Alt+Shift+U", "撤销 / 重做布局"),
            ("Alt+W / Alt+Shift+W", "工程列表，r 改名 / 收起当前工程"),
            ("Alt+E / G", "浏览目录 / Git 改动"),
            ("Alt+B / Q", "切换侧栏 / 刷新 Agent 额度"),
            ("Alt+N / Alt+Shift+N", "通知中心 / 跳到未读面板"),
            ("Alt+M", "锁定或解锁当前面板，锁定时按键直通"),
            ("Ctrl+Shift+N / W", "新建终端 / 关闭当前面板"),
            ("Ctrl+Shift+D / E", "向右分屏 / 向下分屏"),
            ("Ctrl+Shift+C / V", "复制 / 粘贴"),
            ("Ctrl+, / = / - / 0", "设置 / 放大字号 / 缩小字号 / 还原"),
            ("Alt+Shift+D", "窗口转后台，保留全部任务"),
            ("Ctrl+Shift+Q × 2", "三秒内按两次，结束整个会话"),
        ];
        let row_h = ((ui.height - hy - 60.) / lines.len() as f32).clamp(18., 23.);
        let hh = 52.0 + lines.len() as f32 * row_h;
        let layer = draw.add_layer(None);
        layer.push_shadow(hx, hy, hw, hh, 10.0, 14.0, rgba_hex(0x000000, 0.55));
        layer.push_rounded_rect(
            hx,
            hy,
            hw,
            hh,
            10.0,
            rgba_hex(BG_L3, 0.99),
            1.0,
            rgba_hex(BORDER_STRONG, 1.0),
        );
        hits.push(HitRegion {
            rect: [hx, hy, hw, hh],
            target: HitTarget::HelpOverlay,
        });
        layer.push_text(
            atlas,
            "快捷键速查",
            hx + 16.0,
            hy + 12.0,
            12.5,
            TEXT_PRIMARY,
            1.0,
            false,
            true,
            None,
        );
        let esc_r = [hx + hw - 50.0, hy + 9.0, 38.0, 22.0];
        let esc_hov = point_in_rect(ui.hover_pos, esc_r);
        if esc_hov {
            layer.push_rounded_rect(
                esc_r[0],
                esc_r[1],
                esc_r[2],
                esc_r[3],
                5.0,
                rgba_hex(BG_HOVER, 1.0),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_text(
            atlas,
            "Esc",
            esc_r[0] + 9.0,
            text_y_centered(esc_r[1], esc_r[3], 11.0),
            11.0,
            if esc_hov { TEXT_PRIMARY } else { TEXT_MUTED },
            1.0,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect: esc_r,
            target: HitTarget::HelpToggle,
        });
        layer.push_rect(hx + 14.0, hy + 38.0, hw - 28.0, 1.0, rgba_hex(BORDER_SUBTLE, 0.75));

        let mut ly = hy + 46.0;
        for (key_s, desc) in lines {
            let kw = atlas.measure_text_width(key_s, 10.5, true) + 12.0;
            layer.push_rounded_rect(
                hx + 16.0,
                ly - 1.5,
                kw,
                18.0,
                4.0,
                rgba_hex(BG_L2, 1.0),
                0.0,
                [0.0; 4],
            );
            layer.push_text(atlas, key_s, hx + 22.0, ly + 1.0, 10.5, TEXT_PRIMARY, 1.0, true, false, None);
            layer.push_text(
                atlas,
                desc,
                hx + 154.0,
                ly + 1.0,
                11.0,
                TEXT_SECONDARY,
                1.0,
                false,
                false,
                Some(hw - 168.0),
            );
            ly += row_h;
        }
    }
}

#[cfg(test)]
mod tests {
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
        rec.agent = AgentKind::Codex;
        rec.l2_title = Some("Codex 会话".into());
        assert!(agent_mark(rec.agent, false).is_some());
        assert!(agent_mark(rec.agent, true).is_none());
        assert_eq!(session_title(&rec), None);
        rec.manual_title = Some("Codex".into());
        assert_eq!(session_title(&rec), Some("Codex"));
        rec.manual_title = None;
        rec.l2_title = Some("构建失败".into());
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
        assert!(out
            .hits
            .iter()
            .any(|h| matches!(h.target, HitTarget::AgentPlacementMode(AgentLaunchPlacement::Current))));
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
        let overlay = render_cockpit(&mut atlas, &layout, &registry, &HashMap::new(), &telemetry, &ui, 1000);
        assert_eq!(overlay.pane_grid_sizes, squashed.pane_grid_sizes);
        assert!(overlay.hits.iter().any(|h| matches!(h.target, HitTarget::SidebarDirOpen(_) | HitTarget::SidebarFileSelect(_))));
        assert!(!overlay.hits.iter().any(|h| matches!(h.target, HitTarget::PaneBody(_))));
        ui.explorer.close();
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
}

#[cfg(test)]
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
