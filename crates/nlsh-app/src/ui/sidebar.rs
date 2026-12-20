use super::cockpit::{
    format_reset_countdown, friendly_agent_name, pane_badge, point_in_rect, text_y_centered, HitRegion,
    HitTarget, UiState,
};
use crate::render::theme::*;
use crate::render::{DrawLayer, DrawList, GlyphAtlas};
use nlsh_core::{AgentKind, PaneId};
use nlsh_layout::PaneRecord;
use nlsh_telemetry::TelemetrySnapshot;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[path="file_icon.rs"]
pub(super) mod file_icon;
pub const SIDEBAR_LAZY_PAGE: usize = 28;
pub const SIDEBAR_LAZY_BATCH: usize = 24;
// 展开态所有区块共用左右边界，列表文字统一从图标列之后起排。
const INSET: f32 = 12.0;
const SECTION_GAP: f32 = 12.0;
const ICON_COLUMN: f32 = 20.0;
pub(super) const ROW_HEIGHT: f32 = 24.0;
const QUOTA_ROW: f32 = 32.0;
const QUOTA_HEADING: f32 = 24.0;
const MAX_DIR_INDEX: usize = 2000;

#[derive(Debug, Clone)]
pub struct DirEntryInfo {
    pub name: String,
    pub(super) icon:file_icon::Icon,
    pub is_dir: bool,
    pub full_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct DiskSpaceInfo {
    #[cfg_attr(not(test), allow(dead_code))]
    pub total_bytes: u64,
    pub used_percent: u8,
}

#[derive(Debug, Clone, Default)]
pub struct ShellSidebarData {
    pub expanded: std::collections::HashSet<PathBuf>,
    pub git: Option<super::git::Status>,
    pub cwd: String,
    pub entries: Vec<DirEntryInfo>,
    pub loaded_count: usize,
    pub current_disk: Option<DiskSpaceInfo>,
}

impl ShellSidebarData {
    pub fn preserve_loaded_count(&mut self, prev_loaded: usize) {
        self.loaded_count = prev_loaded.max(SIDEBAR_LAZY_PAGE).min(self.entries.len());
    }

    pub fn ensure_lazy_window(&mut self, scroll_idx: usize, visible_rows: usize) -> Vec<PathBuf> {
        let needed = (scroll_idx + visible_rows + 8).min(self.entries.len());
        if needed <= self.loaded_count {
            return Vec::new();
        }
        let old = self.loaded_count;
        let next = (old + SIDEBAR_LAZY_BATCH)
            .max(needed)
            .min(self.entries.len());
        self.loaded_count = next;
        self.entries[old..next]
            .iter()
            .map(|e| e.full_path.clone())
            .collect()
    }
}

pub fn collect_shell_sidebar_data(cwd: &Path) -> ShellSidebarData {
    collect_tree(cwd, Default::default())
}

// The worker enumerates only explicitly expanded branches. Bound the total
// number of indexed entries, including siblings awaiting insertion.
pub fn collect_tree(cwd:&Path,expanded:std::collections::HashSet<PathBuf>)->ShellSidebarData {
    let mut data = ShellSidebarData {
        git: super::git::status(cwd),
        cwd: cwd.to_string_lossy().into_owned(),
        expanded,
        ..Default::default()
    };
    let mut pending=children(cwd,data.git.as_ref(),MAX_DIR_INDEX);
    pending.reverse();
    while let Some(row)=pending.pop(){
        let budget=MAX_DIR_INDEX-data.entries.len()-pending.len()-1;
        if budget>0 && row.is_dir && data.expanded.contains(&row.full_path) {
            pending.extend(children(&row.full_path,data.git.as_ref(),budget).into_iter().rev());
        }
        data.entries.push(row);
    }
    data.loaded_count=data.entries.len().min(SIDEBAR_LAZY_PAGE);
    data.current_disk = query_statvfs(cwd).map(|(total_bytes, used_percent)| DiskSpaceInfo {
        total_bytes,used_percent,
    });
    data
}

fn children(cwd:&Path,git:Option<&super::git::Status>,limit:usize)->Vec<DirEntryInfo>{
    let mut entries = Vec::new();
    if let Ok(rd) = std::fs::read_dir(cwd) {
        for item in rd.flatten().take(limit) {
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            let ft = match item.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            let is_dir = if ft.is_dir() {
                true
            } else if ft.is_symlink() {
                std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false)
            } else {
                false
            };
            entries.push(DirEntryInfo {
                icon:file_icon::classify(&name,is_dir),
                name,
                is_dir,
                full_path: path,
            });
        }
        // 已删除文件在文件系统列表中消失，保留一个可点击的差异入口。
        if let Some(git) = git {
            let present: std::collections::HashSet<_> =
                entries.iter().map(|e| e.full_path.clone()).collect();
            for (path, mark) in &git.marks {
                if *mark == 'D' && path.parent()==Some(cwd) && !present.contains(path) {
                    entries.push(DirEntryInfo {
                        icon:file_icon::classify(&path.to_string_lossy(),false),
                        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                        is_dir: false,
                        full_path: path.clone(),
                    });
                }
            }
        }
        entries.sort_by(|a, b| {
            (
                a.name.starts_with('.'),
                !a.is_dir,
                a.name.to_ascii_lowercase(),
            )
                .cmp(&(
                    b.name.starts_with('.'),
                    !b.is_dir,
                    b.name.to_ascii_lowercase(),
                ))
        });
        entries.truncate(limit);
    }
    entries
}

pub fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.1} TB", b / TB)
    } else if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn shorten_home_path(path: &str) -> String {
    let home = nlsh_core::config::home_dir();
    let home_s = home.to_string_lossy();
    let home_clean = home_s.trim_end_matches('/');
    if path == home_clean {
        return "~".into();
    }
    if let Some(rest) = path.strip_prefix(home_clean) {
        if let Some(sub) = rest.strip_prefix('/') {
            return if sub.is_empty() {
                "~".into()
            } else {
                format!("~/{sub}")
            };
        }
    }
    path.to_string()
}

fn query_statvfs(path: &Path) -> Option<(u64, u8)> {
    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut st) };
    if rc != 0 {
        return None;
    }
    let unit = if st.f_frsize > 0 {
        st.f_frsize as u64
    } else {
        st.f_bsize as u64
    };
    let total = (st.f_blocks as u64).saturating_mul(unit);
    if total == 0 {
        return None;
    }
    let free = (st.f_bfree as u64).saturating_mul(unit);
    let used = total.saturating_sub(free);
    let pct = ((used as f64 / total as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    Some((total, pct))
}

fn disk_level_color(used_percent: u8) -> u32 {
    if used_percent >= 90 {
        STATUS_RED
    } else if used_percent >= 75 {
        STATUS_AMBER
    } else {
        0x7098A7
    }
}

fn disk_text_color(used_percent: u8) -> u32 {
    if used_percent >= 90 {
        STATUS_RED
    } else if used_percent >= 75 {
        STATUS_AMBER
    } else {
        TEXT_SECONDARY
    }
}

fn draw_folder_icon(layer: &mut DrawLayer, x: f32, y: f32, col: u32, alpha: f32) {
    layer.push_rounded_rect(x, y, 5.0, 2.5, 1.0, rgba_hex(col, alpha), 0.0, [0.0; 4]);
    layer.push_rounded_rect(
        x,
        y + 1.5,
        10.5,
        7.0,
        1.5,
        rgba_hex(col, alpha * 0.88),
        0.0,
        [0.0; 4],
    );
}

// 用侧栏现有的绘制原语画三个节点，避免依赖图标字体。
fn draw_branch(layer: &mut DrawLayer, x: f32, y: f32, color: u32) {
    let ink = rgba_hex(color, 1.);
    layer.push_rect(x + 2., y + 4., 1.2, 6., ink);
    layer.push_rect(x + 9., y + 4., 1.2, 3.5, ink);
    layer.push_rounded_rect(x + 2., y + 6.5, 8.2, 1.2, 0.6, ink, 0., [0.; 4]);
    for (dx, dy) in [(0., 0.), (7., 0.), (0., 9.)] {
        layer.push_rounded_rect(x + dx, y + dy, 5., 5., 2.5, [0.; 4], 1.3, ink);
    }
}

// 长路径和分支名优先保留末尾，以区分相同前缀的工作目录和功能分支。
fn fit_label(atlas: &mut GlyphAtlas, text: &str, size: f32, bold: bool, width: f32) -> String {
    if text.len() <= 192 && atlas.measure_text_width_bold(text, size, false, bold) <= width {
        return text.to_owned();
    }
    let ends: Vec<_> = text.char_indices().rev().take(64).map(|(i, _)| i).collect();
    let mut best = String::from("…");
    let mut low = 0;
    let mut high = ends.len();
    while low < high {
        let mid = (low + high) / 2;
        let candidate = format!("…{}", &text[ends[mid]..]);
        if atlas.measure_text_width_bold(&candidate, size, false, bold) <= width {
            best = candidate;
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    best
}

pub fn estimate_single_agent_quota_h(agent: AgentKind, telemetry: &TelemetrySnapshot) -> f32 {
    let q = telemetry.quotas.get(&agent);
    let win_count = q.map(|qi| qi.windows.len().min(3)).unwrap_or(0);
    let has_summary = q.map(|qi| !qi.summary.is_empty()).unwrap_or(false);
    if win_count > 0 {
        QUOTA_HEADING + win_count as f32 * QUOTA_ROW + if has_summary { 16.0 } else { 0.0 }
    } else {
        QUOTA_HEADING + 16.0 + SECTION_GAP
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_sidebar(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    focused_id: PaneId,
    focused_rec: Option<&PaneRecord>,
    telemetry: &TelemetrySnapshot,
    ui: &UiState,
    rect: [f32; 4],
    expanded: bool,
    now_ms: u64,
    hits: &mut Vec<HitRegion>,
) {
    let [sb_x, sb_y, sb_w, sb_h] = rect;
    let agent = focused_rec.map(|r| r.agent).unwrap_or(AgentKind::Shell);

    // 侧边栏外框
    {
        let bg_layer = draw.add_layer(None);
        bg_layer.push_rounded_rect(
            sb_x,
            sb_y,
            sb_w,
            sb_h,
            PANE_RADIUS,
            rgba_hex(if expanded { BG_L1 } else { BG_PANE_UNFOCUSED }, 1.0),
            1.0,
            rgba_hex(BORDER_SUBTLE, 0.8),
        );
    }

    hits.push(HitRegion {
        rect,
        target: HitTarget::SidebarArea,
    });

    let clip_rect = [
        (sb_x + 1.0).max(0.0) as u32,
        (sb_y + 1.0).max(0.0) as u32,
        (sb_w - 2.0).max(1.0) as u32,
        (sb_h - 2.0).max(1.0) as u32,
    ];

    if !expanded {
        let layer = draw.add_layer(Some(clip_rect));
        render_squashed_sidebar(
            layer,
            atlas,
            agent,
            telemetry,
            ui,
            sb_x,
            sb_y,
            sb_w,
            sb_h,
            hits,
        );
        return;
    }

    let quota_t = if ui.sidebar_quota_progress < 0.0 {
        if agent.is_agent() {
            1.0
        } else {
            0.0
        }
    } else {
        ui.sidebar_quota_progress.clamp(0.0, 1.0)
    };
    let active_quota_agent = if agent.is_agent() {
        Some(agent)
    } else if quota_t > 0.01 {
        ui.sidebar_last_agent.filter(|a| a.is_agent())
    } else {
        None
    };

    let header_y = sb_y + 1.0;
    {
        let layer = draw.add_layer(Some(clip_rect));
        // Expanded 顶部 32px 标题栏（与右侧面板头齐平）
        layer.push_rect(
            sb_x + 1.0,
            header_y,
            (sb_w - 2.0).max(10.0),
            PANE_HEADER_H,
            rgba_hex(BG_L2, 0.35),
        );
        layer.push_rect(
            sb_x + INSET,
            header_y + PANE_HEADER_H - 1.0,
            (sb_w - 2.0 * INSET).max(4.0),
            1.0,
            rgba_hex(BORDER_SUBTLE, 0.55),
        );

        let mut hx = sb_x + INSET;
        if let Some(ag) = active_quota_agent.filter(|_| quota_t >= 0.35) {
            let icon_y = header_y + (PANE_HEADER_H - 18.0) * 0.5;
            let ag_col = agent_color(ag);
            if super::cockpit::agent_mark(ag,ui.ascii_icons).is_some() {
                layer.push_rounded_rect(hx,icon_y,18.,18.,5.,rgba_hex(ag_col,0.18),0.,[0.;4]);
                super::cockpit::draw_agent_mark(layer,atlas,ag,ui.ascii_icons,[hx+2.,icon_y+9.],14.,1.);
                hx += ICON_COLUMN + 4.0;
            } else {
                hx += layer.push_text(atlas, friendly_agent_name(ag), hx,
                    text_y_centered(header_y,PANE_HEADER_H,11.5),11.5,TEXT_PRIMARY,1.,false,true,
                    Some((sb_x+sb_w-92.-hx).max(36.))) + 6.;
            }
        } else {
            draw_folder_icon(layer, hx, header_y + 11.5, ACCENT_BASH, 0.9);
            hx += ICON_COLUMN + 4.0;
            let tw = layer.push_text(
                atlas,
                "文件",
                hx,
                text_y_centered(header_y, PANE_HEADER_H, 11.5),
                11.5,
                TEXT_PRIMARY,
                1.0,
                false,
                true,
                None,
            );
            hx += tw + 6.0;
        }
        pane_badge(
            layer, atlas, focused_id, [hx, header_y + PANE_HEADER_H * 0.5],
            focus_edge_color(agent), true, 1.0,
        );

        // 右上 刷新 + Squash 折叠按钮
        let btn_y = header_y + (PANE_HEADER_H - 22.0) * 0.5;
        let tog_r = [sb_x + sb_w - 30.0, btn_y, 22.0, 22.0];
        let tog_hov = point_in_rect(ui.hover_pos, tog_r);
        if tog_hov {
            layer.push_rounded_rect(
                tog_r[0],
                tog_r[1],
                tog_r[2],
                tog_r[3],
                5.0,
                rgba_hex(BG_HOVER, 0.9),
                0.0,
                [0.0; 4],
            );
        }
        let chv_w = atlas.measure_text_width("«", 12.0, false);
        layer.push_text(
            atlas,
            "«",
            tog_r[0] + (tog_r[2] - chv_w) * 0.5,
            text_y_centered(tog_r[1], tog_r[3], 12.0),
            12.0,
            if tog_hov { TEXT_PRIMARY } else { TEXT_MUTED },
            1.0,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect: tog_r,
            target: HitTarget::SidebarToggle,
        });

        let ref_tw = atlas.measure_text_width("刷新", 10.5, false);
        let ref_w = ref_tw + 12.0;
        let ref_r = [tog_r[0] - ref_w - 4.0, btn_y, ref_w, 22.0];
        let ref_hov = point_in_rect(ui.hover_pos, ref_r);
        if ref_hov {
            layer.push_rounded_rect(
                ref_r[0],
                ref_r[1],
                ref_r[2],
                ref_r[3],
                5.0,
                rgba_hex(BG_HOVER, 0.9),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_text(
            atlas,
            "刷新",
            ref_r[0] + (ref_w - ref_tw) * 0.5,
            text_y_centered(ref_r[1], ref_r[3], 10.5),
            10.5,
            if ref_hov { TEXT_PRIMARY } else { TEXT_MUTED },
            1.0,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect: ref_r,
            target: HitTarget::SidebarRefresh,
        });
    }

    let content_top = header_y + PANE_HEADER_H + SECTION_GAP;
    let content_bottom = sb_y + sb_h - SECTION_GAP
        - if ui.explorer.active {super::menu::FOOTER} else {0.};
    let mut cur_quota_h = 0.0;

    // 上半部分：仅当前聚焦 Agent 额度卡片（展开/收起及卡片高度变换均平滑推下目录）
    if let Some(ag) = active_quota_agent.filter(|_| quota_t > 0.01) {
        let target_quota_h = estimate_single_agent_quota_h(ag, telemetry);
        let full_quota_h = if ui.motion.enabled && ui.motion.quota_card_height_anim > 1.0 {
            ui.motion.quota_card_height_anim
        } else {
            target_quota_h
        };
        cur_quota_h = full_quota_h * quota_t;
        let slide_offset = -(full_quota_h - cur_quota_h) * 0.35;
        let q_clip = [
            clip_rect[0],
            content_top.max(0.0) as u32,
            clip_rect[2],
            cur_quota_h.ceil().max(1.0) as u32,
        ];
        let q_layer = draw.add_layer(Some(q_clip));
        render_single_agent_quota_card(
            q_layer,
            atlas,
            ag,
            focused_rec,
            telemetry,
            ui,
            sb_x,
            sb_w,
            content_top + slide_offset,
            quota_t,
            now_ms,
        );
    }

    if cur_quota_h > 1.0 {
        let sep_layer = draw.add_layer(Some(clip_rect));
        sep_layer.push_rect(
            sb_x + INSET,
            content_top + cur_quota_h,
            (sb_w - 2.0 * INSET).max(10.0),
            1.0,
            rgba_hex(BORDER_SUBTLE, 0.55 * quota_t),
        );
    }

    // 下半部分：常驻工作目录与磁盘存储（起点随 cur_quota_h 平滑移动）
    let lower_top = content_top + cur_quota_h + SECTION_GAP * quota_t;
    render_shell_sidebar_body(
        draw,
        clip_rect,
        atlas,
        ui,
        sb_x,
        sb_w,
        lower_top,
        content_bottom,
        hits,
    );
    if ui.explorer.active {
        let layer=draw.add_layer(Some(clip_rect));
        super::menu::footer(layer, atlas, ui, hits, [sb_x, sb_y + sb_h, sb_w]);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_squashed_sidebar(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    agent: AgentKind,
    telemetry: &TelemetrySnapshot,
    ui: &UiState,
    sb_x: f32,
    sb_y: f32,
    sb_w: f32,
    sb_h: f32,
    hits: &mut Vec<HitRegion>,
) {
    let tog_r = [sb_x + (sb_w - 26.0) * 0.5, sb_y + 6.0, 26.0, 26.0];
    let tog_hov = point_in_rect(ui.hover_pos, tog_r);
    layer.push_rounded_rect(
        tog_r[0],
        tog_r[1],
        tog_r[2],
        tog_r[3],
        6.0,
        rgba_hex(if tog_hov { BG_HOVER } else { BG_L2 }, 1.0),
        0.0,
        [0.0; 4],
    );
    let chv_w = atlas.measure_text_width("»", 12.5, false);
    layer.push_text(
        atlas,
        "»",
        tog_r[0] + (tog_r[2] - chv_w) * 0.5,
        text_y_centered(tog_r[1], tog_r[3], 12.5),
        12.5,
        if tog_hov { TEXT_PRIMARY } else { TEXT_SECONDARY },
        1.0,
        false,
        true,
        None,
    );
    hits.push(HitRegion {
        rect: tog_r,
        target: HitTarget::SidebarToggle,
    });

    // 中部垂直状态微轨
    let mid_r = [sb_x + 4.0, sb_y + 42.0, sb_w - 8.0, (sb_h - 74.0).max(80.0)];
    let mut cur_y = sb_y + 48.0;
    if agent == AgentKind::Shell {
        draw_folder_icon(layer, sb_x + (sb_w - 10.5) * 0.5, cur_y, ACCENT_BASH, 0.9);
        cur_y += 18.0;
        let used_pct = ui
            .shell_sidebar
            .current_disk
            .as_ref()
            .map(|d| d.used_percent)
            .unwrap_or(0);
        let fill_col = disk_level_color(used_pct);
        draw_vertical_gauge(layer, sb_x + (sb_w - 4.0) * 0.5, cur_y, 56.0, used_pct, fill_col);
        cur_y += 64.0;
        let pct_s = format!("{used_pct}%");
        let pw = atlas.measure_text_width(&pct_s, 10.0, false);
        layer.push_text(
            atlas,
            &pct_s,
            sb_x + (sb_w - pw) * 0.5,
            cur_y,
            10.0,
            disk_text_color(used_pct),
            1.0,
            false,
            false,
            None,
        );
    } else {
        if !super::cockpit::draw_agent_mark(layer,atlas,agent,ui.ascii_icons,[sb_x+sb_w*0.5-8.,cur_y+9.],16.,1.) {
        let sym = agent.symbol(ui.ascii_icons);
        let sw = atlas.measure_text_width_bold(sym, 12.5, false, true);
        layer.push_text(
            atlas,
            sym,
            sb_x + (sb_w - sw) * 0.5,
            cur_y,
            12.5,
            agent_color(agent),
            1.0,
            false,
            true,
            None,
        );
        }
        cur_y += 20.0;
        let badge = agent.short_badge();
        let bw = atlas.measure_text_width_bold(badge, 10.0, false, true);
        layer.push_text(
            atlas,
            badge,
            sb_x + (sb_w - bw) * 0.5,
            cur_y,
            10.0,
            TEXT_SECONDARY,
            1.0,
            false,
            true,
            None,
        );
        cur_y += 18.0;
        let pct = telemetry
            .quotas
            .get(&agent)
            .and_then(|q| q.windows.first().map(|w| w.used_percent));
        let pct_val = pct.unwrap_or(0);
        let col = quota_dot_color(pct);
        draw_vertical_gauge(layer, sb_x + (sb_w - 4.0) * 0.5, cur_y, 56.0, pct_val, col);
        cur_y += 64.0;
        let pct_s = pct.map(|p| format!("{p}%")).unwrap_or_else(|| "—".into());
        let pw = atlas.measure_text_width(&pct_s, 10.0, false);
        layer.push_text(
            atlas,
            &pct_s,
            sb_x + (sb_w - pw) * 0.5,
            cur_y,
            10.0,
            if pct.map(|p| p >= 60).unwrap_or(false) { col } else { TEXT_MUTED },
            1.0,
            false,
            false,
            None,
        );
    }
    hits.push(HitRegion {
        rect: mid_r,
        target: HitTarget::SidebarToggle,
    });

    // 底部提示点击展开
    let bot_r = [sb_x + 4.0, sb_y + sb_h - 30.0, sb_w - 8.0, 24.0];
    let bw = atlas.measure_text_width("»", 11.0, false);
    layer.push_text(
        atlas,
        "»",
        sb_x + (sb_w - bw) * 0.5,
        text_y_centered(bot_r[1], bot_r[3], 11.0),
        11.0,
        TEXT_MUTED,
        0.75,
        false,
        false,
        None,
    );
    hits.push(HitRegion {
        rect: bot_r,
        target: HitTarget::SidebarToggle,
    });
}

fn draw_vertical_gauge(layer: &mut DrawLayer, x: f32, y: f32, h: f32, used_pct: u8, color: u32) {
    layer.push_rounded_rect(x, y, 4.0, h, 2.0, rgba_hex(BG_L2, 1.0), 0.0, [0.0; 4]);
    let fill_h = (h * (used_pct as f32 / 100.0).clamp(0.05, 1.0)).max(3.0);
    layer.push_rounded_rect(
        x,
        y + (h - fill_h),
        4.0,
        fill_h,
        2.0,
        rgba_hex(color, 0.92),
        0.0,
        [0.0; 4],
    );
}

#[allow(clippy::too_many_arguments)]
fn render_single_agent_quota_card(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    agent: AgentKind,
    focused_rec: Option<&PaneRecord>,
    telemetry: &TelemetrySnapshot,
    ui: &UiState,
    sb_x: f32,
    sb_w: f32,
    card_y: f32,
    alpha: f32,
    now_ms: u64,
) {
    let now_sec = (now_ms / 1000) as i64;
    let cx = sb_x + INSET;
    let cw_in = (sb_w - 2.0 * INSET).max(1.0);
    let focused_q = telemetry.quotas.get(&agent);

    // Agent 名称和面板编号已在侧栏顶部显示，卡片只呈现用量、套餐和模型。
    let label_w = layer.push_text(
        atlas,
        "用量",
        cx,
        card_y,
        11.5,
        TEXT_PRIMARY,
        alpha,
        false,
        true,
        None,
    );
    let plan = focused_q.map_or("", |q| q.plan.trim());
    let model = focused_rec
        .filter(|r| r.agent == agent)
        .map_or("", |r| r.model_name.trim());
    let gap = 8.0;
    let available = (cw_in - label_w - gap).max(0.0);
    let model_w = if model.is_empty() {
        0.0
    } else {
        let limit = if plan.is_empty() { available } else { available * 0.6 };
        atlas.measure_text_width(model, 10.0, false).min(limit)
    };
    let plan_w = if model_w > 0.0 { available - model_w - gap } else { available };
    if !plan.is_empty() && plan_w > 0.0 {
        layer.push_text(
            atlas,
            plan,
            cx + label_w + gap,
            card_y + 1.0,
            10.0,
            TEXT_MUTED,
            alpha,
            false,
            false,
            Some(plan_w),
        );
    }
    if model_w > 0.0 {
        layer.push_text(
            atlas,
            model,
            cx + cw_in - model_w,
            card_y + 1.0,
            10.0,
            TEXT_SECONDARY,
            alpha,
            false,
            false,
            Some(model_w),
        );
    }

    let mut wy = card_y + QUOTA_HEADING;
    if let Some(q) = focused_q {
        if q.windows.is_empty() {
            let msg = if q.summary.is_empty() {
                "暂无用量窗口".to_string()
            } else {
                q.summary.clone()
            };
            layer.push_text(atlas, &msg, cx, wy, 10.5, TEXT_SECONDARY, alpha, false, false, Some(cw_in));
        } else {
            for (idx, win) in q.windows.iter().take(3).enumerate() {
                let cd = format_reset_countdown(win.resets_at_unix_sec, now_sec);
                let left_s = if cd.is_empty() {
                    win.label.clone()
                } else {
                    format!("{} · {}", win.label, cd)
                };
                let anim_pct = ui.motion.quota_bar_display(agent, idx, win.used_percent);
                let show_pct = anim_pct.round().clamp(0.0, 100.0) as u8;
                let pct_s = format!("{show_pct}%");
                let pw = atlas.measure_text_width_bold(&pct_s, 11.0, false, true);
                layer.push_text(
                    atlas,
                    &left_s,
                    cx,
                    wy,
                    10.5,
                    TEXT_SECONDARY,
                    alpha,
                    false,
                    false,
                    Some((cw_in - pw - 6.0).max(40.0)),
                );
                let dot_c = quota_dot_color(Some(win.used_percent));
                layer.push_text(
                    atlas,
                    &pct_s,
                    cx + cw_in - pw,
                    wy,
                    11.0,
                    if show_pct >= 60 { dot_c } else { TEXT_PRIMARY },
                    alpha,
                    false,
                    true,
                    None,
                );
                layer.push_rounded_rect(cx, wy + 17.0, cw_in, 4.5, 2.25, rgba_hex(BG_L2, alpha), 0.0, [0.0; 4]);
                let fw = if anim_pct <= 0.2 {
                    0.0
                } else {
                    (cw_in * (anim_pct / 100.0)).max(3.0)
                };
                if fw > 0.5 {
                    layer.push_rounded_rect(cx, wy + 17.0, fw, 4.5, 2.25, rgba_hex(dot_c, 0.95 * alpha), 0.0, [0.0; 4]);
                }
                wy += QUOTA_ROW;
            }
            if !q.summary.is_empty() {
                layer.push_text(
                    atlas,
                    &q.summary,
                    cx,
                    wy - 2.0,
                    10.0,
                    TEXT_MUTED,
                    alpha,
                    false,
                    false,
                    Some(cw_in),
                );
            }
        }
    } else {
        layer.push_text(
            atlas,
            "暂未检测到凭据，点击右上刷新",
            cx,
            wy,
            10.5,
            TEXT_MUTED,
            0.9 * alpha,
            false,
            false,
            Some(cw_in),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_shell_sidebar_body(
    draw: &mut DrawList,
    clip_rect: [u32; 4],
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    sb_x: f32,
    sb_w: f32,
    top_y: f32,
    bottom_y: f32,
    hits: &mut Vec<HitRegion>,
) {
    let total_avail = (bottom_y - top_y).max(0.0);
    if total_avail < 90.0 {
        return;
    }

    let data = &ui.shell_sidebar;
    let pad_x = INSET;
    let inner_w = (sb_w - pad_x * 2.0).max(60.0);

    let storage_h = if data.current_disk.is_some() { 38.0 } else { 0.0 };
    let dir_bottom = (bottom_y - storage_h - 6.0).max(top_y + 60.0);

    // Keep the root, parent shortcut and branch on one line.
    let mut cy = top_y;
    let path_hover;
    {
        let header_layer = draw.add_layer(Some(clip_rect));
        let left = sb_x + pad_x;
        let right = left + inner_w;
        let title_h = 20.;
        let mut title_w = inner_w;
        if let Some(git) = &data.git {
            let dirty = git.count > 0;
            let dot_w = if dirty { 11. } else { 0. };
            let max_label = (inner_w * 0.51 - 18. - dot_w).max(12.);
            let label = fit_label(atlas, &git.branch, 11.5, false, max_label);
            let label_w = atlas.measure_text_width(&label, 11.5, false).ceil();
            let x = right - label_w - dot_w - 18.;
            title_w = (x - left - 10.).max(1.);
            let rect = [x - 4., cy - 2., right - x + 8., title_h + 4.];
            let color = if point_in_rect(ui.hover_pos, rect) { ACCENT_BASH } else { TEXT_SECONDARY };
            draw_branch(header_layer, x, cy + 3., color);
            header_layer.push_text(atlas, &label, x + 18., text_y_centered(cy, title_h, 11.5),
                11.5, color, 1., false, false, None);
            if dirty {
                header_layer.push_rounded_rect(right - 5., cy + 7.5, 5., 5., 2.5,
                    rgba_hex(STATUS_ORANGE, 0.95), 0., [0.; 4]);
            }
            hits.push(HitRegion { rect, target: HitTarget::GitOpen });
        }
        let cwd=Path::new(&data.cwd);
        let mut name_x=left;
        if let Some(parent)=cwd.parent() {
            let rect=[left-4.,cy-2.,22.,title_h+4.];
            let hovered=point_in_rect(ui.hover_pos,rect);
            header_layer.push_text(atlas,"↑",left, text_y_centered(cy,title_h,13.),13.,
                if hovered {TEXT_PRIMARY}else{TEXT_MUTED},1.,false,false,None);
            hits.push(HitRegion{rect,target:HitTarget::SidebarDirOpen(parent.to_owned())});
            name_x+=20.;
        }
        let name=cwd.file_name().and_then(|n|n.to_str()).unwrap_or(&data.cwd);
        let width=(title_w-(name_x-left)).max(8.);
        path_hover=point_in_rect(ui.hover_pos,[name_x,cy,width,title_h]);
        let title=fit_label(atlas,name,12.5,true,width);
        header_layer.push_text(atlas,&title,name_x,text_y_centered(cy,title_h,12.5),12.5,TEXT_PRIMARY,1.,false,true,Some(width));
        cy+=title_h+6.;
        if let Some(q)=&ui.explorer.query {
            let subtitle=fit_label(atlas,&format!("/ {q}│   {} 项",ui.explorer.rows.len()),11.,false,inner_w);
            header_layer.push_text(atlas,&subtitle,left,cy,11.,ACCENT_BASH,1.,false,false,Some(inner_w));
            cy+=21.;
        }
    }

    // 目录行共用一个滚动偏移。
    let list_top = cy;
    let row_h = ROW_HEIGHT;
    let list_avail = (dir_bottom - list_top - 14.0).max(0.0);
    let explorer = &ui.explorer;
    let max_loaded = if explorer.active { explorer.rows.len() }
        else { data.loaded_count.min(data.entries.len()) };
    let vis_rows = (list_avail / row_h).floor().max(1.0) as usize;
    let max_start = max_loaded.saturating_sub(vis_rows);
    let scroll_vis = if explorer.active {
        explorer.scroll_start(vis_rows,max_start) as f32
    } else if ui.motion.enabled {
        ui.motion.sidebar_scroll_visual
    } else {
        ui.sidebar_scroll as f32
    }
    .clamp(0.0, max_start as f32);
    let start_idx = (scroll_vis.floor() as usize).min(max_start);
    let frac_px = -(scroll_vis - scroll_vis.floor()) * row_h;

    if list_avail > 4.0 && max_loaded > 0 {
        let list_clip = [
            (sb_x + 1.0).max(0.0) as u32,
            list_top.max(0.0) as u32,
            (sb_w - 2.0).max(1.0) as u32,
            list_avail.ceil().max(1.0) as u32,
        ];
        let list_layer = draw.add_layer(Some(list_clip));
        let end_idx = (start_idx + vis_rows + 2).min(max_loaded);
        for row in start_idx..end_idx {
            let idx = if explorer.active { explorer.rows[row] } else { row };
            let Some(entry) = data.entries.get(idx) else { continue };
            let motion=ui.motion.dir_rows.get(&entry.full_path).filter(|_|ui.motion.enabled);
            let alpha=motion.map_or(1.,|m|m.appear_t);
            let ry = list_top + ((row - start_idx) as f32) * row_h + frac_px;
            if ry + row_h < list_top || ry > list_top + list_avail {continue;}
            let rr=[sb_x+6.,ry,sb_w-12.,row_h-1.];
            let hov=point_in_rect(ui.hover_pos,rr);
            let selected=explorer.selected.as_ref()==Some(&entry.full_path);
            let marked=explorer.marked.contains(&entry.full_path);
            let mut highlight=rr;
            if selected && explorer.active {highlight[1]+=ui.menu_motion.offset(row,row-start_idx,vis_rows,row_h);}
            if marked {
                list_layer.push_rounded_rect(rr[0],ry,rr[2],rr[3],4.,rgba_hex(ACCENT_PRIMARY,0.095),0.,[0.;4]);
            }
            super::explorer::draw_row(list_layer,highlight,selected,explorer.active&&ui.window_focused,hov);
            let text_color=if hov||marked||(selected&&explorer.active){TEXT_PRIMARY}else{TEXT_SECONDARY};
            let hit_y0 = ry.max(list_top);
            let hit_y1 = (ry + row_h - 1.0).min(list_top + list_avail);
            let depth=entry.full_path.strip_prefix(&data.cwd).map_or(0,|p|p.components().count().saturating_sub(1));
            let level=if explorer.query.is_some(){0}else{depth.min(9)};
            let gutter=sb_x+pad_x+4.;
            let indent=level as f32*15.;
            let icon_x=gutter+indent+10.;
            // Only the contents ease into place. Row hit regions stay fixed while dragging or clicking.
            let content_y=ry+motion.map_or(0.,|m|m.offset_y);
            let mid=content_y+rr[3]*0.5;
            for n in 0..level {
                list_layer.push_rect(gutter+n as f32*15.,ry,1.,row_h,rgba_hex(TEXT_MUTED,0.19*alpha));
            }
            if marked {
                list_layer.push_rounded_rect(rr[0]+3.,mid-2.,4.,4.,2.,rgba_hex(ACCENT_PRIMARY,0.95),0.,[0.;4]);
            }
            let open=entry.is_dir && explorer.expanded.contains(&entry.full_path);
            if entry.is_dir {
                list_layer.push_text(atlas,if open{"▾"}else{"▸"},icon_x-13.,text_y_centered(content_y,rr[3],11.),11.,TEXT_MUTED,alpha,false,false,None);
            }
            file_icon::draw(list_layer,atlas,entry.icon,open,icon_x,mid,alpha*motion.map_or(0.92,|m|0.92+0.08*m.highlight_t));
            let mark=data.git.as_ref().and_then(|g|g.marks.get(&entry.full_path));
            let right=sb_x+sb_w-pad_x;
            if let Some(&code)=mark{
                let color=super::git::color(code);
                if matches!(code,'●'|'?'){
                    let radius=if code=='?' {1.7}else{2.2};
                    list_layer.push_rounded_rect(right-5.-radius,mid-radius,radius*2.,radius*2.,radius,rgba_hex(color,alpha*0.69),0.,[0.;4]);
                }else{
                    list_layer.push_text(atlas,&code.to_string(),right-9.,text_y_centered(content_y,rr[3],10.5),10.5,color,alpha*0.82,true,false,None);
                }
            }
            let name_x=icon_x+22.;
            let name_w=(right-name_x-if mark.is_some(){16.}else{0.}).max(1.);
            list_layer.push_text(atlas,&entry.name,name_x,text_y_centered(content_y,rr[3],12.),12.,text_color,alpha,false,false,Some(name_w));
            if hit_y1>hit_y0+4.{
                let path=entry.full_path.clone();
                hits.push(HitRegion{rect:[rr[0],hit_y0,rr[2],hit_y1-hit_y0],
                    target:if entry.is_dir {HitTarget::SidebarDirOpen(path)}else{HitTarget::SidebarFileSelect(path)}});
            }
        }
    }

    let footer_layer = draw.add_layer(Some(clip_rect));
    let hint_txt = if path_hover {
        Some(fit_label(atlas,&shorten_home_path(&data.cwd),10.,false,inner_w))
    } else if explorer.active {
        Some(if explorer.directory.as_deref().is_some_and(|p| p != data.cwd) {
            "读取中…".into()
        } else if max_loaded == 0 {
            if explorer.query.is_some() { "没有匹配的文件".into() } else { "目录为空或无法读取".into() }
        } else {
            if explorer.marked.is_empty(){ format!("{} / {}", explorer.cursor + 1, max_loaded) }
            else {format!("已选 {} 项",explorer.marked.len())}
        })
    } else if max_loaded < data.entries.len() {
        Some(format!(
            "已加载 {max_loaded}/{}",
            data.entries.len()
        ))
    } else if start_idx + vis_rows < max_loaded {
        Some(format!(
            "还有 {} 项",
            max_loaded - (start_idx + vis_rows)
        ))
    } else {
        None
    };
    if let Some(txt) = hint_txt {
        if dir_bottom >= list_top + 12.0 {
            footer_layer.push_text(
                atlas,
                &txt,
                sb_x + pad_x,
                dir_bottom - 13.0,
                10.0,
                TEXT_MUTED,
                0.85,
                false,
                false,
                Some(inner_w),
            );
        }
    }

    // 下区：极简当前盘空间占比
    if let Some(disk) = &data.current_disk {
        let sy = dir_bottom + 4.0;
        footer_layer.push_rect(
            sb_x + INSET,
            sy,
            (sb_w - 2.0 * INSET).max(10.0),
            1.0,
            rgba_hex(BORDER_SUBTLE, 0.55),
        );
        let label_y = sy + SECTION_GAP;
        footer_layer.push_text(
            atlas,
            "当前盘",
            sb_x + pad_x,
            label_y,
            10.5,
            TEXT_MUTED,
            1.0,
            false,
            false,
            None,
        );
        let anim_pct = ui.motion.disk_bar_display(disk.used_percent);
        let show_pct = anim_pct.round().clamp(0.0, 100.0) as u8;
        let pct_txt = format!("{show_pct}%");
        let pct_w = atlas.measure_text_width_bold(&pct_txt, 11.0, false, true);
        footer_layer.push_text(
            atlas,
            &pct_txt,
            sb_x + sb_w - pad_x - pct_w,
            label_y,
            11.0,
            disk_text_color(disk.used_percent),
            1.0,
            false,
            true,
            None,
        );

        let bar_y = label_y + 17.0;
        footer_layer.push_rounded_rect(
            sb_x + pad_x,
            bar_y,
            inner_w,
            2.5,
            1.25,
            rgba_hex(BG_L2, 1.0),
            0.0,
            [0.0; 4],
        );
        let fill_w = if anim_pct <= 0.2 {
            0.0
        } else {
            (inner_w * (anim_pct / 100.0)).max(3.0)
        };
        if fill_w > 0.5 {
            footer_layer.push_rounded_rect(
                sb_x + pad_x,
                bar_y,
                fill_w,
                2.5,
                1.25,
                rgba_hex(disk_level_color(disk.used_percent), 0.95),
                0.0,
                [0.0; 4],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_and_branch_share_one_row() {
        let mut atlas = GlyphAtlas::new(13.5);
        let mut ui = UiState::default();
        ui.shell_sidebar.cwd = "/tmp/stcmd".into();
        let long = "feature/very-long-branch-name/目录标题优化";
        let label = fit_label(&mut atlas, long, 11.5, false, 84.);
        assert!(label.starts_with('…') && label.ends_with("优化"));
        assert!(atlas.measure_text_width(&label, 11.5, false) <= 84.);
        for (name, count) in [("", 0), ("main", 0), ("main", 2), (long, 1)] {
            ui.shell_sidebar.git = (!name.is_empty()).then(|| super::super::git::Status {
                branch: name.into(), count, ..Default::default()
            });
            let mut draw = DrawList::default();
            let mut hits = Vec::new();
            render_shell_sidebar_body(&mut draw, [0, 0, 252, 500], &mut atlas,
                &ui, 0., 252., 0., 500., &mut hits);
            let parent = hits.iter().find(|h| matches!(h.target, HitTarget::SidebarDirOpen(_))).unwrap();
            assert_eq!(parent.rect[1], -2.);
            let branch = hits.iter().find(|h| matches!(h.target, HitTarget::GitOpen));
            assert_eq!(branch.is_some(), !name.is_empty());
            if let Some(hit) = branch {
                assert!(hit.rect[0] > 112.);
                assert_eq!(hit.rect[0] + hit.rect[2], 244.);
            }
            let dots = draw.layers.iter().flat_map(|l| &l.rects)
                .filter(|r| r.fill_color == rgba_hex(STATUS_ORANGE, 0.95)).count();
            assert_eq!(dots, usize::from(count > 0));
        }
    }

    #[test]
    fn format_bytes_human_scales_cleanly() {
        assert_eq!(format_bytes_human(512), "512 B");
        assert_eq!(format_bytes_human(2048), "2.0 KB");
        assert_eq!(format_bytes_human(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes_human(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn collect_shell_sidebar_data_reads_dir_and_disk() {
        let data = collect_shell_sidebar_data(Path::new("."));
        assert!(!data.entries.is_empty());
        assert!(data.current_disk.is_some());
        let disk = data.current_disk.as_ref().unwrap();
        assert!(disk.total_bytes > 0);
        assert!(disk.used_percent <= 100);
    }

    #[test]
    fn collect_shell_sidebar_data_pages_rows_without_stat_calls() {
        let dir = std::env::temp_dir().join(format!("nlsh-gui-lazy-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..40 {
            let p = dir.join(format!("file_{i:02}.txt"));
            std::fs::write(p, format!("content-{i}")).unwrap();
        }

        let mut data = collect_shell_sidebar_data(&dir);
        assert_eq!(data.entries.len(), 40);
        assert_eq!(data.loaded_count, SIDEBAR_LAZY_PAGE);
        assert_eq!(data.entries[0].name, "file_00.txt");

        let newly_loaded = data.ensure_lazy_window(25, 16);
        assert_eq!(data.loaded_count, 40);
        assert_eq!(newly_loaded.len(), 40 - SIDEBAR_LAZY_PAGE);
        assert!(newly_loaded.contains(&data.entries[35].full_path));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
