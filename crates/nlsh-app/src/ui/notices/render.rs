use super::{summarize_cards, BoardCard, BoardSummary, Lane, Scope, ViewMode};
use crate::render::{theme::*, DrawLayer, DrawList, GlyphAtlas};
use crate::ui::cockpit::{
    draw_agent_mark, point_in_rect, text_y_centered, HitRegion, HitTarget, UiState,
};
use nlsh_layout::PaneRegistry;

pub const WIDE_BOARD_W: f32 = 820.0;

fn clip([x, y, w, h]: [f32; 4]) -> [u32; 4] {
    [
        x.floor().max(0.0) as u32,
        y.floor().max(0.0) as u32,
        w.ceil().max(1.0) as u32,
        h.ceil().max(1.0) as u32,
    ]
}

pub fn render(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    registry: &PaneRegistry,
    focused: nlsh_core::PaneId,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    now: u64,
) {
    let c = &ui.notices;
    if !c.open {
        render_toast_popup(draw, atlas, ui, hits, now);
        return;
    }

    hits.clear();
    let en = crate::ui::i18n::is_en();
    let wide = ui.width >= WIDE_BOARD_W;

    // 若未经过 CockpitApp 同步（如无头单元测试），自动从当前 Registry 合成卡片。
    let fallback;
    let cards: &[BoardCard] = if !c.board.is_empty() {
        &c.board
    } else {
        fallback = c.fallback_board_from_registry(registry, focused, &ui.projects.current);
        &fallback
    };

    let in_scope = |card: &BoardCard| c.scope == Scope::All || card.in_current_project;
    let summary = summarize_cards(cards.iter().filter(|card| in_scope(card)));

    let (w, h) = if wide && c.view == ViewMode::Board {
        (
            (ui.width - 44.0).clamp(760.0, 1080.0),
            (ui.height - 62.0).clamp(430.0, 680.0),
        )
    } else if c.view == ViewMode::Events {
        let visible = (((ui.height - 160.0) / 50.0).clamp(1.0, 9.0) as usize)
            .min(c.items.len().max(1));
        (
            (ui.width - 32.0).clamp(280.0, 560.0),
            (96.0 + 50.0 * visible as f32 + crate::ui::menu::FOOTER).min(ui.height - 40.0),
        )
    } else {
        (
            (ui.width - 24.0).clamp(264.0, 560.0),
            (ui.height - 54.0).clamp(340.0, 620.0),
        )
    };

    let x = ((ui.width - w) * 0.5).floor();
    let y = ((ui.height - h) * 0.44 + ui.menu_motion.rise)
        .floor()
        .clamp(8.0, (ui.height - h - 8.0).max(8.0));

    let layer = draw.add_layer(None);
    layer.push_rect(0.0, 0.0, ui.width, ui.height, rgba_hex(0, 0.50));
    layer.push_drop_shadow(x, y, w, h, 12.0, 28.0, 12.0, rgba_hex(0, 0.60));
    layer.push_gradient_rect(
        x,
        y,
        w,
        h,
        12.0,
        rgba_hex(BG_L2, 1.0),
        rgba_hex(BG_L1_FOCUSED, 1.0),
        1.0,
        rgba_hex(BORDER_STRONG, 0.95),
        0.08,
    );
    hits.push(HitRegion {
        rect: [x, y, w, h],
        target: HitTarget::NoticeArea,
    });

    // 1. 顶栏：标题 + 视图切换 + 工程范围 + 全部已读 + 免打扰
    let header_h = 46.0;
    render_header(layer, atlas, ui, hits, [x, y, w, header_h], &summary, en);
    layer.push_rect(
        x + 14.0,
        y + header_h,
        w - 28.0,
        1.0,
        rgba_hex(BORDER_SUBTLE, 0.72),
    );

    let footer_top = y + h - crate::ui::menu::FOOTER;

    if c.view == ViewMode::Events {
        render_events_body(
            layer,
            atlas,
            ui,
            hits,
            [x, y + header_h + 6.0, w, footer_top - (y + header_h + 6.0)],
            now,
            en,
        );
    } else if wide {
        // 2. 宽屏 KPI 摘要条
        let kpi_y = y + header_h + 4.0;
        let kpi_h = 30.0;
        render_kpi_strip(layer, atlas, ui, hits, [x + 14.0, kpi_y, w - 28.0, kpi_h], &summary, en);

        // 3. 三列横向看板 + 底部可折叠“已读 · 待命”抽屉
        let body_y = kpi_y + kpi_h + 6.0;
        let body_h = (footer_top - body_y - 4.0).max(160.0);
        render_wide_board(
            draw,
            atlas,
            ui,
            hits,
            cards,
            &in_scope,
            [x + 14.0, body_y, w - 28.0, body_h],
            now,
            en,
        );
    } else {
        // 窄屏：4 段状态标签 + 单列卡片流
        let body_y = y + header_h + 6.0;
        let body_h = (footer_top - body_y - 4.0).max(140.0);
        render_narrow_board(
            draw,
            atlas,
            ui,
            hits,
            cards,
            &in_scope,
            &summary,
            [x + 12.0, body_y, w - 24.0, body_h],
            now,
            en,
        );
    }

    let footer_layer = draw.add_layer(None);
    crate::ui::menu::footer(footer_layer, atlas, ui, hits, [x, y + h, w]);
}

fn render_toast_popup(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    now: u64,
) {
    let c = &ui.notices;
    if now >= c.popup_until || ui.help_overlay_open || ui.agent_menu_open {
        return;
    }
    let Some(n) = c.items.front() else { return };
    let w = (ui.width - 28.0).min(296.0);
    let x = ui.width - w - 14.0;
    let y = TOP_BAR_H + 10.0;
    let layer = draw.add_layer(None);
    layer.push_drop_shadow(x, y, w, 66.0, 10.0, 18.0, 8.0, rgba_hex(0, 0.52));
    layer.push_gradient_rect(
        x,
        y,
        w,
        66.0,
        10.0,
        rgba_hex(BG_L3, 0.99),
        rgba_hex(BG_L2, 0.99),
        1.0,
        rgba_hex(BORDER_STRONG, 0.95),
        0.08,
    );
    layer.push_rounded_rect(
        x + 12.0,
        y + 14.0,
        3.0,
        38.0,
        1.5,
        rgba_hex(n.kind.color(), 1.0),
        0.0,
        [0.0; 4],
    );
    layer.push_text(
        atlas,
        &n.title(),
        x + 26.0,
        y + 12.0,
        12.0,
        TEXT_PRIMARY,
        1.0,
        false,
        true,
        Some(w - 36.0),
    );
    layer.push_text(
        atlas,
        &n.body(),
        x + 26.0,
        y + 35.0,
        12.0,
        n.kind.color(),
        1.0,
        false,
        false,
        Some(w - 36.0),
    );
    hits.push(HitRegion {
        rect: [x, y, w, 66.0],
        target: HitTarget::NoticeJump(n.pane),
    });
}

#[allow(clippy::too_many_arguments)]
fn render_header(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    [x, y, w, h]: [f32; 4],
    summary: &BoardSummary,
    en: bool,
) {
    let c = &ui.notices;
    let title = match c.view {
        ViewMode::Board => if en { "Task Board" } else { "任务看板" },
        ViewMode::Events => if en { "Event Log" } else { "事件流" },
    };
    let title_x = x + 16.0;
    let title_w = atlas.measure_text_width_bold(title, 14.0, false, true);
    layer.push_text(
        atlas,
        title,
        title_x,
        text_y_centered(y, h, 14.0),
        14.0,
        TEXT_PRIMARY,
        1.0,
        false,
        true,
        None,
    );

    // 右侧动作按钮（从右往左排，确保窄屏下不与标题碰撞）
    let mut rx = x + w - 14.0;
    let btn_h = 24.0;
    let btn_y = y + (h - btn_h) * 0.5;

    let mute_lbl = if c.muted {
        if en { "Muted" } else { "免打扰" }
    } else if w < 380.0 {
        if en { "Bell" } else { "提醒" }
    } else if en {
        "Alerts"
    } else {
        "提醒中"
    };
    let mw = atlas.measure_text_width(mute_lbl, 11.0, false) + 16.0;
    let mute_r = [rx - mw, btn_y, mw, btn_h];
    let mute_hov = point_in_rect(ui.hover_pos, mute_r);
    layer.push_rounded_rect(
        mute_r[0],
        mute_r[1],
        mute_r[2],
        mute_r[3],
        6.0,
        if c.muted {
            rgba_hex(STATUS_ORANGE, if mute_hov { 0.24 } else { 0.14 })
        } else {
            rgba_hex(if mute_hov { BG_HOVER } else { BG_L3 }, 0.85)
        },
        0.75,
        if c.muted {
            rgba_hex(STATUS_ORANGE, 0.45)
        } else {
            rgba_hex(BORDER_SUBTLE, 0.95)
        },
    );
    layer.push_text(
        atlas,
        mute_lbl,
        mute_r[0] + 8.0,
        text_y_centered(mute_r[1], mute_r[3], 11.0),
        11.0,
        if c.muted {
            STATUS_ORANGE
        } else if mute_hov {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        },
        1.0,
        false,
        false,
        None,
    );
    hits.push(HitRegion {
        rect: mute_r,
        target: HitTarget::NoticeMute,
    });
    rx = mute_r[0] - 6.0;

    // 全部已读按钮（有未读时展示）
    let unread_any = c.count() > 0 || summary.unread > 0;
    if unread_any && rx > title_x + title_w + 80.0 {
        let lbl = if w < 420.0 {
            if en { "Read" } else { "全已读" }
        } else if en {
            "Read All"
        } else {
            "全部已读"
        };
        let rw = atlas.measure_text_width(lbl, 11.0, false) + 16.0;
        let rr = [rx - rw, btn_y, rw, btn_h];
        let hov = point_in_rect(ui.hover_pos, rr);
        layer.push_rounded_rect(
            rr[0],
            rr[1],
            rr[2],
            rr[3],
            6.0,
            rgba_hex(ACCENT_PRIMARY, if hov { 0.24 } else { 0.13 }),
            0.75,
            rgba_hex(ACCENT_PRIMARY, if hov { 0.50 } else { 0.30 }),
        );
        layer.push_text(
            atlas,
            lbl,
            rr[0] + 8.0,
            text_y_centered(rr[1], rr[3], 11.0),
            11.0,
            if hov { TEXT_PRIMARY } else { ACCENT_PRIMARY },
            1.0,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect: rr,
            target: HitTarget::NoticeReadAll,
        });
        rx = rr[0] - 6.0;
    }

    // 左侧分段控件：[看板 | 事件] 与 [全部工程 / 当前工程]
    let mut lx = title_x + title_w + 12.0;

    let board_lbl = if en { "Board" } else { "看板" };
    let ev_lbl = if en { "Log" } else { "事件" };
    let bw = atlas.measure_text_width(board_lbl, 10.5, false) + 14.0;
    let ew = atlas.measure_text_width(ev_lbl, 10.5, false) + 14.0;
    let seg_w = bw + ew + 4.0;
    if lx + seg_w + 8.0 <= rx {
        let seg_r = [lx, btn_y, seg_w, btn_h];
        let hov = point_in_rect(ui.hover_pos, seg_r);
        layer.push_rounded_rect(
            seg_r[0],
            seg_r[1],
            seg_r[2],
            seg_r[3],
            6.0,
            rgba_hex(BG_L0, 0.85),
            0.75,
            rgba_hex(if hov { BORDER_STRONG } else { BORDER_SUBTLE }, 0.9),
        );
        let active_x = if c.view == ViewMode::Board {
            seg_r[0] + 2.0
        } else {
            seg_r[0] + 2.0 + bw
        };
        let active_w = if c.view == ViewMode::Board { bw } else { ew };
        layer.push_rounded_rect(
            active_x,
            seg_r[1] + 2.0,
            active_w,
            btn_h - 4.0,
            4.5,
            rgba_hex(ACCENT_PRIMARY, 0.22),
            0.6,
            rgba_hex(ACCENT_PRIMARY, 0.40),
        );
        layer.push_text(
            atlas,
            board_lbl,
            seg_r[0] + 9.0,
            text_y_centered(seg_r[1], seg_r[3], 10.5),
            10.5,
            if c.view == ViewMode::Board { TEXT_PRIMARY } else { TEXT_MUTED },
            1.0,
            false,
            c.view == ViewMode::Board,
            None,
        );
        layer.push_text(
            atlas,
            ev_lbl,
            seg_r[0] + 2.0 + bw + 7.0,
            text_y_centered(seg_r[1], seg_r[3], 10.5),
            10.5,
            if c.view == ViewMode::Events { TEXT_PRIMARY } else { TEXT_MUTED },
            1.0,
            false,
            c.view == ViewMode::Events,
            None,
        );
        hits.push(HitRegion {
            rect: seg_r,
            target: HitTarget::NoticeViewToggle,
        });
        lx += seg_w + 8.0;
    }

    // 工程范围胶囊（仅在看板视图显示）
    if c.view == ViewMode::Board {
        let scope_lbl = match c.scope {
            Scope::All => if en { "All Projects" } else { "全部工程" },
            Scope::Current => if en { "Current Project" } else { "当前工程" },
        };
        let sw = atlas.measure_text_width(scope_lbl, 10.5, false) + 16.0;
        if lx + sw + 8.0 <= rx {
            let sr = [lx, btn_y, sw, btn_h];
            let hov = point_in_rect(ui.hover_pos, sr);
            let is_cur = c.scope == Scope::Current;
            layer.push_rounded_rect(
                sr[0],
                sr[1],
                sr[2],
                sr[3],
                6.0,
                if is_cur {
                    rgba_hex(ACCENT_PRIMARY, if hov { 0.22 } else { 0.14 })
                } else {
                    rgba_hex(if hov { BG_HOVER } else { BG_L3 }, 0.72)
                },
                0.75,
                rgba_hex(if is_cur { ACCENT_PRIMARY } else { BORDER_SUBTLE }, 0.65),
            );
            layer.push_text(
                atlas,
                scope_lbl,
                sr[0] + 8.0,
                text_y_centered(sr[1], sr[3], 10.5),
                10.5,
                if is_cur || hov { TEXT_PRIMARY } else { TEXT_SECONDARY },
                1.0,
                false,
                false,
                None,
            );
            hits.push(HitRegion {
                rect: sr,
                target: HitTarget::NoticeScopeToggle,
            });
        }
    }
}

fn render_kpi_strip(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    [x, y, w, h]: [f32; 4],
    summary: &BoardSummary,
    en: bool,
) {
    let mut items: Vec<(String, u32, usize, bool)> = vec![
        (
            if en { format!("Approval {}", summary.approvals) } else { format!("待审批 {}", summary.approvals) },
            STATUS_ORANGE,
            0,
            summary.approvals > 0,
        ),
        (
            if en { format!("Answer {}", summary.questions) } else { format!("待回答 {}", summary.questions) },
            ACCENT_BASH,
            0,
            summary.questions > 0,
        ),
    ];
    if summary.errors > 0 {
        items.push((
            if en { format!("Error {}", summary.errors) } else { format!("报错 {}", summary.errors) },
            STATUS_RED,
            0,
            true,
        ));
    }
    items.push((
        if en { format!("Unread {}", summary.unread) } else { format!("未读 {}", summary.unread) },
        STATUS_GREEN,
        1,
        summary.unread > 0,
    ));
    items.push((
        if en { format!("Working {}", summary.running) } else { format!("进行中 {}", summary.running) },
        ACCENT_NL,
        2,
        summary.running > 0,
    ));
    items.push((
        if en { format!("Read {}", summary.read) } else { format!("已读 {}", summary.read) },
        TEXT_MUTED,
        3,
        false,
    ));

    let mut cx = x;
    let ph = 22.0;
    let py = y + (h - ph) * 0.5;
    for (label, color, lane_idx, hot) in items {
        let tw = atlas.measure_text_width(&label, 11.0, false);
        let pw = tw + 24.0;
        if cx + pw > x + w {
            break;
        }
        let r = [cx, py, pw, ph];
        let hov = point_in_rect(ui.hover_pos, r);
        let active_lane = ui.notices.active_lane.index() == lane_idx;
        let fill = if hot {
            rgba_hex(color, if hov { 0.22 } else { 0.13 })
        } else if hov || active_lane {
            rgba_hex(BG_HOVER, 0.65)
        } else {
            rgba_hex(BG_L0, 0.52)
        };
        let border = if hot {
            rgba_hex(color, if hov { 0.52 } else { 0.30 })
        } else {
            rgba_hex(BORDER_SUBTLE, 0.65)
        };
        layer.push_rounded_rect(r[0], r[1], r[2], r[3], 11.0, fill, 0.75, border);
        layer.push_rounded_rect(
            r[0] + 8.0,
            r[1] + (ph - 6.0) * 0.5,
            6.0,
            6.0,
            3.0,
            rgba_hex(color, if hot { 1.0 } else { 0.60 }),
            0.0,
            [0.0; 4],
        );
        layer.push_text(
            atlas,
            &label,
            r[0] + 18.0,
            text_y_centered(r[1], r[3], 11.0),
            11.0,
            if hot { TEXT_PRIMARY } else { TEXT_SECONDARY },
            1.0,
            false,
            hot,
            None,
        );
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::NoticeLane(lane_idx),
        });
        cx += pw + 8.0;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_wide_board(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    cards: &[BoardCard],
    in_scope: &impl Fn(&BoardCard) -> bool,
    [x, y, w, h]: [f32; 4],
    now: u64,
    en: bool,
) {
    let c = &ui.notices;
    let read_cards: Vec<&BoardCard> = cards
        .iter()
        .filter(|card| card.lane == Lane::Read && in_scope(card))
        .collect();
    let drawer_h = if c.read_expanded { 116.0 } else { 36.0 };
    let gap = 10.0;
    let top_h = (h - drawer_h - gap).max(120.0);
    let col_w = ((w - gap * 2.0) / 3.0).floor();

    for (col_idx, lane) in Lane::TOP.into_iter().enumerate() {
        let cx = x + col_idx as f32 * (col_w + gap);
        let lane_cards: Vec<&BoardCard> = cards
            .iter()
            .filter(|card| card.lane == lane && in_scope(card))
            .collect();
        let active = c.active_lane == lane;
        let selected_idx = c.lane_cursor[lane.index()].min(lane_cards.len().saturating_sub(1));

        let tray = draw.add_layer(Some(clip([cx, y, col_w, top_h])));
        let accent = lane.accent();
        tray.push_rounded_rect(
            cx,
            y,
            col_w,
            top_h,
            9.0,
            if active {
                rgba_hex(BG_L1, 0.88)
            } else {
                rgba_hex(BG_L0, 0.62)
            },
            if active { 1.0 } else { 0.75 },
            if active {
                rgba_hex(accent, 0.45)
            } else {
                rgba_hex(BORDER_SUBTLE, 0.62)
            },
        );

        // 列头
        let head_h = 32.0;
        let head_r = [cx, y, col_w, head_h];
        tray.push_rounded_rect(
            cx + 11.0,
            y + (head_h - 7.0) * 0.5,
            7.0,
            7.0,
            3.5,
            rgba_hex(accent, if lane_cards.is_empty() { 0.45 } else { 1.0 }),
            0.0,
            [0.0; 4],
        );
        let title = lane.title();
        let tw = atlas.measure_text_width_bold(title, 12.0, false, true);
        tray.push_text(
            atlas,
            title,
            cx + 24.0,
            text_y_centered(y, head_h, 12.0),
            12.0,
            if active { TEXT_PRIMARY } else { TEXT_SECONDARY },
            1.0,
            false,
            true,
            None,
        );
        // 计数徽章
        let cnt = lane_cards.len().to_string();
        let cw = atlas.measure_text_width_bold(&cnt, 10.5, false, true) + 12.0;
        let cnt_x = cx + 30.0 + tw;
        tray.push_rounded_rect(
            cnt_x,
            y + (head_h - 18.0) * 0.5,
            cw,
            18.0,
            9.0,
            rgba_hex(
                if lane_cards.is_empty() { BORDER_SUBTLE } else { accent },
                if lane_cards.is_empty() { 0.45 } else { 0.20 },
            ),
            0.0,
            [0.0; 4],
        );
        tray.push_text(
            atlas,
            &cnt,
            cnt_x + 6.0,
            text_y_centered(y, head_h, 10.5),
            10.5,
            if lane_cards.is_empty() { TEXT_MUTED } else { accent },
            1.0,
            false,
            true,
            None,
        );
        // 右上快捷键编号
        let key_hint = format!("{}", col_idx + 1);
        tray.push_text(
            atlas,
            &key_hint,
            cx + col_w - 18.0,
            text_y_centered(y, head_h, 10.5),
            10.5,
            if active { accent } else { TEXT_MUTED },
            if active { 0.95 } else { 0.55 },
            true,
            false,
            None,
        );
        hits.push(HitRegion {
            rect: head_r,
            target: HitTarget::NoticeLane(col_idx),
        });
        tray.push_rect(
            cx + 10.0,
            y + head_h,
            col_w - 20.0,
            1.0,
            rgba_hex(BORDER_SUBTLE, 0.55),
        );

        let list_y = y + head_h + 8.0;
        let list_h = (top_h - head_h - 14.0).max(40.0);
        if lane_cards.is_empty() {
            let hint = lane.empty_hint();
            let hw = atlas.measure_text_width(hint, 11.5, false);
            tray.push_text(
                atlas,
                hint,
                cx + (col_w - hw).max(16.0) * 0.5,
                list_y + (list_h - 16.0) * 0.42,
                11.5,
                TEXT_MUTED,
                0.78,
                false,
                false,
                Some(col_w - 24.0),
            );
            continue;
        }

        let card_h = 80.0;
        let card_gap = 8.0;
        let step = card_h + card_gap;
        let visible = ((list_h + card_gap) / step).floor().max(1.0) as usize;
        let start = if active {
            selected_idx
                .saturating_sub(visible / 2)
                .min(lane_cards.len().saturating_sub(visible))
        } else {
            0
        };

        for (slot, card) in lane_cards.iter().enumerate().skip(start).take(visible) {
            let cy = list_y + (slot - start) as f32 * step;
            let is_sel = active && slot == selected_idx;
            render_task_card(
                tray,
                atlas,
                ui,
                hits,
                card,
                [cx + 8.0, cy, col_w - 16.0, card_h],
                is_sel,
                false,
                now,
                en,
            );
        }

        // 溢出提示
        let remaining = lane_cards.len().saturating_sub(start + visible);
        if remaining > 0 {
            let more = if en {
                format!("+{remaining} more")
            } else {
                format!("还有 {remaining} 项")
            };
            let mw = atlas.measure_text_width(&more, 10.0, false);
            tray.push_text(
                atlas,
                &more,
                cx + (col_w - mw) * 0.5,
                y + top_h - 15.0,
                10.0,
                TEXT_MUTED,
                0.85,
                false,
                false,
                None,
            );
        }
    }

    // 底部：已读 · 待命 折叠/展开抽屉
    let dy = y + top_h + gap;
    render_read_drawer(
        draw,
        atlas,
        ui,
        hits,
        &read_cards,
        [x, dy, w, drawer_h],
        now,
        en,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_read_drawer(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    read_cards: &[&BoardCard],
    [x, y, w, h]: [f32; 4],
    now: u64,
    en: bool,
) {
    let c = &ui.notices;
    let active = c.active_lane == Lane::Read;
    let expanded = c.read_expanded;
    let layer = draw.add_layer(Some(clip([x, y, w, h])));

    layer.push_rounded_rect(
        x,
        y,
        w,
        h,
        9.0,
        if active {
            rgba_hex(BG_L1, 0.90)
        } else {
            rgba_hex(BG_L0, 0.56)
        },
        if active { 1.0 } else { 0.75 },
        if active {
            rgba_hex(ACCENT_PRIMARY, 0.45)
        } else {
            rgba_hex(BORDER_SUBTLE, 0.62)
        },
    );

    let head_h = if expanded { 30.0 } else { h };
    let head_r = [x, y, w, head_h];
    let hov = point_in_rect(ui.hover_pos, head_r);
    if hov && !expanded {
        layer.push_rounded_rect(
            x + 1.0,
            y + 1.0,
            w - 2.0,
            h - 2.0,
            8.0,
            rgba_hex(BG_HOVER, 0.45),
            0.0,
            [0.0; 4],
        );
    }

    let arrow = if expanded { "▾" } else { "▸" };
    layer.push_text(
        atlas,
        arrow,
        x + 12.0,
        text_y_centered(y, head_h, 11.5),
        11.5,
        if active || hov { TEXT_PRIMARY } else { TEXT_MUTED },
        1.0,
        false,
        false,
        None,
    );
    let title = Lane::Read.title();
    let tw = atlas.measure_text_width_bold(title, 11.5, false, true);
    layer.push_text(
        atlas,
        title,
        x + 26.0,
        text_y_centered(y, head_h, 11.5),
        11.5,
        if active { TEXT_PRIMARY } else { TEXT_SECONDARY },
        1.0,
        false,
        true,
        None,
    );
    let cnt = read_cards.len().to_string();
    let cw = atlas.measure_text_width(&cnt, 10.5, false) + 12.0;
    let cnt_x = x + 32.0 + tw;
    layer.push_rounded_rect(
        cnt_x,
        y + (head_h - 17.0) * 0.5,
        cw,
        17.0,
        8.5,
        rgba_hex(BORDER_SUBTLE, 0.55),
        0.0,
        [0.0; 4],
    );
    layer.push_text(
        atlas,
        &cnt,
        cnt_x + 6.0,
        text_y_centered(y, head_h, 10.5),
        10.5,
        TEXT_MUTED,
        1.0,
        false,
        false,
        None,
    );

    let toggle_lbl = if expanded {
        if en { "o Collapse" } else { "o 折叠" }
    } else if en {
        "o Expand"
    } else {
        "o 展开"
    };
    let toggle_w = atlas.measure_text_width(toggle_lbl, 10.5, false) + 14.0;
    let toggle_x = x + w - toggle_w - 10.0;
    layer.push_text(
        atlas,
        toggle_lbl,
        toggle_x + 7.0,
        text_y_centered(y, head_h, 10.5),
        10.5,
        if hov { TEXT_PRIMARY } else { TEXT_MUTED },
        1.0,
        false,
        false,
        None,
    );
    hits.push(HitRegion {
        rect: head_r,
        target: HitTarget::NoticeToggleReadDrawer,
    });

    if !expanded {
        // 折叠态内联预览芯片
        let mut px = cnt_x + cw + 14.0;
        let max_x = toggle_x - 10.0;
        for card in read_cards.iter().take(6) {
            let chip = format!("p{} {}", card.pane.0, card.title);
            let chip_w = (atlas.measure_text_width(&chip, 10.5, false) + 18.0).min(168.0);
            if px + chip_w > max_x {
                break;
            }
            let cr = [px, y + (head_h - 20.0) * 0.5, chip_w, 20.0];
            layer.push_rounded_rect(
                cr[0],
                cr[1],
                cr[2],
                cr[3],
                5.0,
                rgba_hex(BG_L2, 0.72),
                0.6,
                rgba_hex(BORDER_SUBTLE, 0.65),
            );
            layer.push_text(
                atlas,
                &chip,
                cr[0] + 7.0,
                text_y_centered(cr[1], cr[3], 10.5),
                10.5,
                TEXT_MUTED,
                0.92,
                false,
                false,
                Some(chip_w - 11.0),
            );
            px += chip_w + 6.0;
        }
        return;
    }

    layer.push_rect(
        x + 10.0,
        y + head_h,
        w - 20.0,
        1.0,
        rgba_hex(BORDER_SUBTLE, 0.55),
    );
    if read_cards.is_empty() {
        layer.push_text(
            atlas,
            Lane::Read.empty_hint(),
            x + 16.0,
            y + head_h + 26.0,
            11.5,
            TEXT_MUTED,
            0.78,
            false,
            false,
            None,
        );
        return;
    }

    // 展开态：横向紧凑已读卡片条（支持 h/l 左右选择）
    let card_gap = 8.0;
    let inner_w = w - 20.0;
    let visible = ((inner_w + card_gap) / 196.0).floor().clamp(2.0, 5.0) as usize;
    let card_w = ((inner_w - card_gap * (visible as f32 - 1.0)) / visible as f32).floor();
    let card_h = (h - head_h - 14.0).max(58.0);
    let sel_idx = c.lane_cursor[Lane::Read.index()].min(read_cards.len().saturating_sub(1));
    let start = if active {
        sel_idx
            .saturating_sub(visible / 2)
            .min(read_cards.len().saturating_sub(visible))
    } else {
        0
    };
    let cy = y + head_h + 7.0;
    for (slot, card) in read_cards.iter().enumerate().skip(start).take(visible) {
        let cx = x + 10.0 + (slot - start) as f32 * (card_w + card_gap);
        render_task_card(
            layer,
            atlas,
            ui,
            hits,
            card,
            [cx, cy, card_w, card_h],
            active && slot == sel_idx,
            true,
            now,
            en,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_narrow_board(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    cards: &[BoardCard],
    in_scope: &impl Fn(&BoardCard) -> bool,
    summary: &BoardSummary,
    [x, y, w, h]: [f32; 4],
    now: u64,
    en: bool,
) {
    let c = &ui.notices;
    let layer = draw.add_layer(Some(clip([x, y, w, h])));

    // 4 段状态切换条（h/l 或 1-4 切换）
    let tab_h = 30.0;
    let tab_gap = 6.0;
    let tab_w = ((w - tab_gap * 3.0) / 4.0).floor();
    let counts = [
        summary.action_total(),
        summary.unread,
        summary.running,
        summary.read,
    ];
    for (i, lane) in Lane::ALL.into_iter().enumerate() {
        let tx = x + i as f32 * (tab_w + tab_gap);
        let tr = [tx, y, tab_w, tab_h];
        let active = c.active_lane == lane;
        let hov = point_in_rect(ui.hover_pos, tr);
        let accent = lane.accent();
        layer.push_rounded_rect(
            tr[0],
            tr[1],
            tr[2],
            tr[3],
            7.0,
            if active {
                rgba_hex(accent, 0.18)
            } else if hov {
                rgba_hex(BG_HOVER, 0.65)
            } else {
                rgba_hex(BG_L0, 0.60)
            },
            if active { 0.9 } else { 0.6 },
            if active {
                rgba_hex(accent, 0.45)
            } else {
                rgba_hex(BORDER_SUBTLE, 0.6)
            },
        );
        let lbl = if tab_w >= 86.0 {
            format!("{} {}", lane.short_title(), counts[i])
        } else {
            format!("{}:{}", i + 1, counts[i])
        };
        let lw = atlas.measure_text_width_bold(&lbl, 11.0, false, active);
        layer.push_text(
            atlas,
            &lbl,
            tr[0] + (tr[2] - lw).max(8.0) * 0.5,
            text_y_centered(tr[1], tr[3], 11.0),
            11.0,
            if active {
                TEXT_PRIMARY
            } else if counts[i] > 0 && i < 3 {
                accent
            } else {
                TEXT_MUTED
            },
            1.0,
            false,
            active,
            Some(tr[2] - 8.0),
        );
        hits.push(HitRegion {
            rect: tr,
            target: HitTarget::NoticeLane(i),
        });
    }

    let lane = c.active_lane;
    let lane_cards: Vec<&BoardCard> = cards
        .iter()
        .filter(|card| card.lane == lane && in_scope(card))
        .collect();
    let list_y = y + tab_h + 10.0;
    let list_h = (h - tab_h - 12.0).max(60.0);

    if lane_cards.is_empty() {
        let hint = lane.empty_hint();
        let hw = atlas.measure_text_width(hint, 12.0, false);
        layer.push_text(
            atlas,
            hint,
            x + (w - hw).max(16.0) * 0.5,
            list_y + (list_h - 18.0) * 0.4,
            12.0,
            TEXT_MUTED,
            0.85,
            false,
            false,
            Some(w - 24.0),
        );
        return;
    }

    let card_h = 78.0;
    let card_gap = 8.0;
    let step = card_h + card_gap;
    let visible = ((list_h + card_gap) / step).floor().max(1.0) as usize;
    let sel = c.lane_cursor[lane.index()].min(lane_cards.len().saturating_sub(1));
    let start = sel
        .saturating_sub(visible / 2)
        .min(lane_cards.len().saturating_sub(visible));

    for (slot, card) in lane_cards.iter().enumerate().skip(start).take(visible) {
        let cy = list_y + (slot - start) as f32 * step;
        render_task_card(
            layer,
            atlas,
            ui,
            hits,
            card,
            [x, cy, w, card_h],
            slot == sel,
            lane == Lane::Read,
            now,
            en,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_task_card(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    card: &BoardCard,
    [x, y, w, h]: [f32; 4],
    selected: bool,
    compact_read: bool,
    now: u64,
    en: bool,
) {
    let rect = [x, y, w, h];
    let hov = point_in_rect(ui.hover_pos, rect);
    let (badge_text, badge_color) = card.status_badge();
    let muted = compact_read && !selected && !hov;

    // 卡片底板（选中带微光渐变，悬停提亮，已读态克制降饱和）
    let (top_c, bot_c, bw, bc, sheen) = if selected {
        (
            rgba_hex(ACCENT_PRIMARY, 0.20),
            rgba_hex(BG_L2, 0.98),
            1.2,
            rgba_hex(ACCENT_PRIMARY, 0.62),
            0.06,
        )
    } else if hov {
        (
            rgba_hex(BG_HOVER, 0.92),
            rgba_hex(BG_L2, 0.96),
            0.9,
            rgba_hex(BORDER_STRONG, 0.90),
            0.04,
        )
    } else if muted {
        (
            rgba_hex(BG_L1, 0.78),
            rgba_hex(BG_L0, 0.86),
            0.7,
            rgba_hex(BORDER_SUBTLE, 0.65),
            0.0,
        )
    } else {
        let urgent_border = if card.lane == Lane::Action {
            rgba_hex(badge_color, 0.34)
        } else {
            rgba_hex(BORDER_SUBTLE, 0.88)
        };
        (
            rgba_hex(BG_L2, 0.98),
            rgba_hex(BG_L1_FOCUSED, 0.98),
            0.85,
            urgent_border,
            0.03,
        )
    };
    layer.push_gradient_rect(x, y, w, h, 8.5, top_c, bot_c, bw, bc, sheen);

    // 左侧 3px 状态竖条
    layer.push_rounded_rect(
        x + 4.5,
        y + 9.0,
        3.0,
        (h - 18.0).max(12.0),
        1.5,
        rgba_hex(
            if selected { ACCENT_PRIMARY } else { badge_color },
            if muted { 0.45 } else { 0.95 },
        ),
        0.0,
        [0.0; 4],
    );

    // 行 1：Agent 图标 + 面板 ID + 未读圆点 + 所属工程胶囊
    let row1_y = y + 8.0;
    let mut lx = x + 14.0;
    let icon_alpha = if muted { 0.65 } else { 0.96 };
    if draw_agent_mark(
        layer,
        atlas,
        card.agent,
        ui.ascii_icons,
        [lx, row1_y + 8.0],
        13.0,
        icon_alpha,
    ) {
        lx += 18.0;
    } else {
        let mark = card.agent.short_badge();
        layer.push_text(
            atlas,
            mark,
            lx,
            row1_y + 1.5,
            10.5,
            agent_color(card.agent),
            icon_alpha,
            true,
            true,
            None,
        );
        lx += atlas.measure_text_width(mark, 10.5, true) + 6.0;
    }

    let id_lbl = format!("p{}", card.pane.0);
    let id_w = atlas.measure_text_width_bold(&id_lbl, 11.0, true, true);
    layer.push_text(
        atlas,
        &id_lbl,
        lx,
        row1_y + 1.0,
        11.0,
        if muted { TEXT_MUTED } else { TEXT_PRIMARY },
        1.0,
        true,
        true,
        None,
    );
    lx += id_w + 6.0;

    if card.unread {
        layer.push_rounded_rect(
            lx,
            row1_y + 5.0,
            6.5,
            6.5,
            3.25,
            rgba_hex(badge_color, 1.0),
            0.0,
            [0.0; 4],
        );
        lx += 11.0;
    }
    if card.hidden {
        let hl = if en { "hidden" } else { "隐藏" };
        let hw = atlas.measure_text_width(hl, 9.5, false);
        if lx + hw + 52.0 < x + w {
            layer.push_text(
                atlas,
                hl,
                lx,
                text_y_centered(row1_y, 16.5, 9.5),
                9.5,
                TEXT_MUTED,
                0.85,
                false,
                false,
                None,
            );
            lx += hw + 6.0;
        }
    }

    // 右上工程名标签
    let proj_max_w = ((x + w - 10.0) - lx).clamp(0.0, (w * 0.44).min(124.0));
    if proj_max_w >= 34.0 && !card.project.is_empty() {
        let pw = (atlas.measure_text_width(&card.project, 10.0, false) + 16.0).min(proj_max_w);
        let px = x + w - 9.0 - pw;
        layer.push_rounded_rect(
            px,
            row1_y,
            pw,
            16.5,
            4.5,
            rgba_hex(
                if card.in_current_project { BG_L3 } else { ACCENT_PRIMARY },
                if card.in_current_project { 0.85 } else { 0.14 },
            ),
            0.5,
            rgba_hex(
                if card.in_current_project { BORDER_SUBTLE } else { ACCENT_PRIMARY },
                if card.in_current_project { 0.7 } else { 0.32 },
            ),
        );
        layer.push_text(
            atlas,
            &card.project,
            px + 6.5,
            text_y_centered(row1_y, 16.5, 10.0),
            10.0,
            if card.in_current_project { TEXT_MUTED } else { ACCENT_PRIMARY },
            1.0,
            false,
            false,
            Some(pw - 10.0),
        );
    }

    // 行 2：任务主标题
    let row2_y = y + if compact_read { 27.0 } else { 29.0 };
    let title_alpha = if muted { 0.78 } else { 1.0 };
    layer.push_text(
        atlas,
        &card.title,
        x + 14.0,
        row2_y,
        if compact_read { 11.5 } else { 12.5 },
        if muted { TEXT_SECONDARY } else { TEXT_PRIMARY },
        title_alpha,
        false,
        card.unread || selected,
        Some(w - 24.0),
    );

    // 行 3：状态胶囊 + 耗时 / 右下快捷已读切换或 Context 迷你进度条
    let row3_y = y + h - 25.0;
    let badge_w = (atlas.measure_text_width_bold(&badge_text, 10.0, false, true) + 16.0)
        .min((w * 0.56).max(62.0));
    layer.push_rounded_rect(
        x + 14.0,
        row3_y,
        badge_w,
        18.0,
        5.0,
        rgba_hex(badge_color, if muted { 0.08 } else { 0.16 }),
        0.6,
        rgba_hex(badge_color, if muted { 0.18 } else { 0.36 }),
    );
    layer.push_text(
        atlas,
        &badge_text,
        x + 20.5,
        text_y_centered(row3_y, 18.0, 10.0),
        10.0,
        if muted { TEXT_MUTED } else { badge_color },
        1.0,
        false,
        !muted,
        Some(badge_w - 10.0),
    );

    let age = format_age_short(now, card.timestamp(), en);
    let age_x = x + 14.0 + badge_w + 7.0;
    let right_limit = x + w - 10.0;

    // 悬停或选中时显示一键“标已读 / 标未读”微型按钮；否则显示 Context 进度条或模型名
    let mut toggle_rect = None;
    if (hov || selected) && w >= 170.0 {
        let act_lbl = if card.unread {
            if en { "Read" } else { "已读" }
        } else if en {
            "Unread"
        } else {
            "标未读"
        };
        let aw = atlas.measure_text_width(act_lbl, 10.0, false) + 12.0;
        let ar = [right_limit - aw, row3_y, aw, 18.0];
        if ar[0] > age_x + 20.0 {
            let ahov = point_in_rect(ui.hover_pos, ar);
            let tint = if card.unread { STATUS_GREEN } else { ACCENT_BASH };
            layer.push_rounded_rect(
                ar[0],
                ar[1],
                ar[2],
                ar[3],
                5.0,
                rgba_hex(tint, if ahov { 0.28 } else { 0.14 }),
                0.7,
                rgba_hex(tint, if ahov { 0.58 } else { 0.34 }),
            );
            layer.push_text(
                atlas,
                act_lbl,
                ar[0] + 6.0,
                text_y_centered(ar[1], ar[3], 10.0),
                10.0,
                if ahov { TEXT_PRIMARY } else { tint },
                1.0,
                false,
                false,
                None,
            );
            toggle_rect = Some(ar);
        }
    }

    let meta_right = if let Some(ar) = toggle_rect {
        ar[0] - 6.0
    } else if !compact_read {
        draw_card_context(layer, atlas, card, age_x + 30.0, right_limit, row3_y)
    } else {
        right_limit
    };

    if meta_right > age_x + 18.0 {
        layer.push_text(
            atlas,
            &age,
            age_x,
            text_y_centered(row3_y, 18.0, 10.0),
            10.0,
            TEXT_MUTED,
            0.88,
            true,
            false,
            Some(meta_right - age_x),
        );
    }

    // 命中区域：先推整张卡片，再推快捷已读按钮（后者在最顶层优先命中）
    hits.push(HitRegion {
        rect,
        target: HitTarget::NoticeJump(card.pane),
    });
    if let Some(ar) = toggle_rect {
        hits.push(HitRegion {
            rect: ar,
            target: HitTarget::NoticeToggleRead(card.pane),
        });
    }
}

fn draw_card_context(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    card: &BoardCard,
    min_x: f32,
    right_x: f32,
    row_y: f32,
) -> f32 {
    if let Some(pct) = card.context.percent {
        let pct_s = format!("{pct}%");
        let pw = atlas.measure_text_width(&pct_s, 10.0, true);
        let bar_w = 30.0;
        let total = bar_w + 5.0 + pw;
        if right_x - total < min_x {
            return right_x;
        }
        let col = if pct >= 85 {
            STATUS_RED
        } else if pct >= 60 {
            STATUS_AMBER
        } else {
            STATUS_GREEN
        };
        let bx = right_x - total;
        let by = row_y + 7.0;
        layer.push_rounded_rect(bx, by, bar_w, 4.0, 2.0, rgba_hex(BG_L0, 0.9), 0.0, [0.0; 4]);
        let fill_w = (bar_w * (pct as f32 / 100.0)).clamp(2.0, bar_w);
        layer.push_rounded_rect(bx, by, fill_w, 4.0, 2.0, rgba_hex(col, 0.9), 0.0, [0.0; 4]);
        layer.push_text(
            atlas,
            &pct_s,
            bx + bar_w + 5.0,
            text_y_centered(row_y, 18.0, 10.0),
            10.0,
            if pct >= 85 { STATUS_RED } else { TEXT_MUTED },
            0.95,
            true,
            pct >= 85,
            None,
        );
        return bx - 6.0;
    }
    if !card.model_name.is_empty() {
        let short = short_model_name(&card.model_name);
        let mw = atlas.measure_text_width(short, 10.0, false).min(78.0);
        if right_x - mw >= min_x {
            layer.push_text(
                atlas,
                short,
                right_x - mw,
                text_y_centered(row_y, 18.0, 10.0),
                10.0,
                TEXT_MUTED,
                0.85,
                false,
                false,
                Some(mw),
            );
            return right_x - mw - 6.0;
        }
    }
    right_x
}

fn short_model_name(raw: &str) -> &str {
    let s = raw.rsplit('/').next().unwrap_or(raw);
    s.strip_prefix("claude-")
        .or_else(|| s.strip_prefix("gemini-"))
        .unwrap_or(s)
}

#[allow(clippy::too_many_arguments)]
fn render_events_body(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    [x, y, w, h]: [f32; 4],
    now: u64,
    en: bool,
) {
    let c = &ui.notices;
    if c.items.is_empty() {
        let msg = if en { "No events yet" } else { "暂无历史事件" };
        let mw = atlas.measure_text_width(msg, 12.0, false);
        layer.push_text(
            atlas,
            msg,
            x + (w - mw) * 0.5,
            y + (h - 18.0) * 0.42,
            12.0,
            TEXT_SECONDARY,
            0.9,
            false,
            false,
            None,
        );
        return;
    }
    let row_h = 48.0;
    let visible = ((h / row_h).floor().max(1.0) as usize).min(c.items.len());
    let start = c
        .selected
        .saturating_sub(visible / 2)
        .min(c.items.len().saturating_sub(visible));

    for (i, n) in c.items.iter().enumerate().skip(start).take(visible) {
        let top = y + (i - start) as f32 * row_h;
        let r = [x + 10.0, top, w - 20.0, row_h - 2.0];
        let sel = i == c.selected;
        let hov = point_in_rect(ui.hover_pos, r);
        if sel || hov {
            let row_y = top
                + if sel {
                    ui.menu_motion.offset(i, i - start, visible, row_h)
                } else {
                    0.0
                };
            layer.push_gradient_rect(
                r[0],
                row_y,
                r[2],
                r[3],
                7.0,
                if sel {
                    rgba_hex(ACCENT_PRIMARY, 0.20)
                } else {
                    rgba_hex(BG_HOVER, 0.72)
                },
                if sel {
                    rgba_hex(ACCENT_PRIMARY, 0.11)
                } else {
                    rgba_hex(BG_HOVER, 0.55)
                },
                if sel { 1.0 } else { 0.0 },
                if sel {
                    rgba_hex(ACCENT_PRIMARY, 0.35)
                } else {
                    [0.0; 4]
                },
                if sel { 0.05 } else { 0.0 },
            );
            if sel {
                layer.push_rounded_rect(
                    r[0] + 1.0,
                    row_y + 9.0,
                    2.5,
                    r[3] - 18.0,
                    1.25,
                    rgba_hex(ACCENT_PRIMARY, 0.95),
                    0.0,
                    [0.0; 4],
                );
            }
        }
        if n.unread {
            layer.push_rounded_rect(
                x + 20.0,
                top + 19.0,
                7.0,
                7.0,
                3.5,
                rgba_hex(n.kind.color(), 1.0),
                0.0,
                [0.0; 4],
            );
        }
        layer.push_text(
            atlas,
            &n.title(),
            x + 36.0,
            top + 6.0,
            12.0,
            TEXT_PRIMARY,
            1.0,
            false,
            true,
            Some(w - 130.0),
        );
        layer.push_text(
            atlas,
            &n.body(),
            x + 36.0,
            top + 25.0,
            11.5,
            n.kind.color(),
            1.0,
            false,
            false,
            Some(w - 60.0),
        );
        let ago = format_age_short(now, n.time, en);
        let aw = atlas.measure_text_width(&ago, 11.0, true);
        layer.push_text(
            atlas,
            &ago,
            x + w - 22.0 - aw,
            top + 15.0,
            11.0,
            TEXT_MUTED,
            1.0,
            true,
            false,
            None,
        );
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::NoticeJump(n.pane),
        });
    }
}

fn format_age_short(now: u64, ts: u64, en: bool) -> String {
    let secs = now.saturating_sub(ts) / 1000;
    if secs < 60 {
        if en { "now" } else { "刚刚" }.into()
    } else if secs < 3600 {
        let m = secs / 60;
        if en { format!("{m}m") } else { format!("{m}分钟前") }
    } else {
        let h = secs / 3600;
        if en { format!("{h}h") } else { format!("{h}小时前") }
    }
}
