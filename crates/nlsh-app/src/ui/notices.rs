//! 任务看板与通知中心：按「需你介入 / 未读结果 / 进行中 / 已读待命」组织跨工程面板，
//! 保留事件流、桌面提醒与完整 Vim 键位导航。
mod render;

use super::cockpit::friendly_agent_name;
use crate::render::theme::*;
use nlsh_core::{AgentActivity as State, AgentKind, ContextUsage, PaneId, QuotaInfo};
use nlsh_layout::PaneRegistry;
use std::collections::{HashMap, HashSet, VecDeque};

pub use render::render;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Confirm,
    Question,
    Error,
    Exit(i32),
    Quota,
    Ready,
}

impl Kind {
    pub fn priority(self) -> u8 {
        match self {
            Self::Confirm | Self::Question => 0,
            Self::Error | Self::Exit(_) => 1,
            Self::Quota => 2,
            Self::Ready => 3,
        }
    }

    pub fn color(self) -> u32 {
        match self {
            Self::Confirm | Self::Quota => STATUS_ORANGE,
            Self::Question => ACCENT_BASH,
            Self::Ready => STATUS_GREEN,
            _ => STATUS_RED,
        }
    }

    pub fn label(self) -> String {
        let en = super::i18n::is_en();
        match self {
            Self::Confirm => if en { "Awaiting approval" } else { "等待权限审批" }.into(),
            Self::Question => if en { "Waiting for answer" } else { "等待你的回答" }.into(),
            Self::Error => if en { "Execution error" } else { "执行报错" }.into(),
            Self::Exit(code) => {
                if en {
                    format!("Exited with code {code}")
                } else {
                    format!("异常退出 · 退出码 {code}")
                }
            }
            Self::Quota => if en { "Quota reached 90%" } else { "额度使用已达 90%" }.into(),
            Self::Ready => if en { "Turn finished · unread" } else { "本轮结束 · 等待查收" }.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lane {
    #[default]
    Action,
    Unread,
    Running,
    Read,
}

impl Lane {
    pub const ALL: [Self; 4] = [Self::Action, Self::Unread, Self::Running, Self::Read];
    pub const TOP: [Self; 3] = [Self::Action, Self::Unread, Self::Running];

    pub fn index(self) -> usize {
        match self {
            Self::Action => 0,
            Self::Unread => 1,
            Self::Running => 2,
            Self::Read => 3,
        }
    }

    pub fn from_index(i: usize) -> Self {
        match i {
            0 => Self::Action,
            1 => Self::Unread,
            2 => Self::Running,
            _ => Self::Read,
        }
    }

    pub fn title(self) -> &'static str {
        let en = super::i18n::is_en();
        match self {
            Self::Action => if en { "Needs Action" } else { "需你介入" },
            Self::Unread => if en { "Unread Results" } else { "未读结果" },
            Self::Running => if en { "Working" } else { "进行中" },
            Self::Read => if en { "Read & Idle" } else { "已读 · 待命" },
        }
    }

    pub fn short_title(self) -> &'static str {
        let en = super::i18n::is_en();
        match self {
            Self::Action => if en { "Action" } else { "待介入" },
            Self::Unread => if en { "Unread" } else { "未读" },
            Self::Running => if en { "Active" } else { "进行中" },
            Self::Read => if en { "Read" } else { "已读" },
        }
    }

    pub fn accent(self) -> u32 {
        match self {
            Self::Action => STATUS_ORANGE,
            Self::Unread => STATUS_GREEN,
            Self::Running => ACCENT_NL,
            Self::Read => TEXT_MUTED,
        }
    }

    pub fn empty_hint(self) -> &'static str {
        let en = super::i18n::is_en();
        match self {
            Self::Action => if en { "No approvals or questions" } else { "暂无待审批或待回答" },
            Self::Unread => if en { "All caught up" } else { "结果均已读" },
            Self::Running => if en { "No active tasks" } else { "暂无运行中任务" },
            Self::Read => if en { "No idle panes" } else { "暂无已读面板" },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    #[default]
    Board,
    Events,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    All,
    Current,
}

#[derive(Debug, Clone)]
pub struct BoardCard {
    pub pane: PaneId,
    pub project: String,
    pub in_current_project: bool,
    pub focused: bool,
    pub hidden: bool,
    pub agent: AgentKind,
    pub activity: State,
    pub title: String,
    pub model_name: String,
    pub context: ContextUsage,
    pub last_active_ms: u64,
    pub unread: bool,
    pub notice_kind: Option<Kind>,
    pub notice_time: Option<u64>,
    pub lane: Lane,
}

impl BoardCard {
    pub fn classify(activity: State, unread: bool) -> Lane {
        match activity {
            State::WaitingConfirm | State::WaitingInput | State::Error => Lane::Action,
            State::Exited(c) if c != 0 => Lane::Action,
            _ if unread => Lane::Unread,
            State::Thinking | State::ToolRunning | State::Running => Lane::Running,
            _ => Lane::Read,
        }
    }

    pub fn status_badge(&self) -> (String, u32) {
        let en = super::i18n::is_en();
        match self.activity {
            State::WaitingConfirm => (if en { "Approval" } else { "待审批" }.into(), STATUS_ORANGE),
            State::WaitingInput => (if en { "Answer" } else { "待回答" }.into(), ACCENT_BASH),
            State::Error => (if en { "Error" } else { "执行报错" }.into(), STATUS_RED),
            State::Exited(c) if c != 0 => (
                if en { format!("Exit {c}") } else { format!("退出 {c}") },
                STATUS_RED,
            ),
            _ if self.lane == Lane::Unread => match self.notice_kind {
                Some(Kind::Ready) => (if en { "Done · Unread" } else { "已完成 · 未读" }.into(), STATUS_GREEN),
                Some(Kind::Quota) => (if en { "Quota 90%" } else { "额度预警" }.into(), STATUS_ORANGE),
                Some(Kind::Confirm) => (if en { "Approval · Unread" } else { "审批 · 未读" }.into(), STATUS_ORANGE),
                Some(Kind::Question) => (if en { "Answer · Unread" } else { "提问 · 未读" }.into(), ACCENT_BASH),
                Some(Kind::Error | Kind::Exit(_)) => (if en { "Error · Unread" } else { "报错 · 未读" }.into(), STATUS_RED),
                None => (if en { "Unread" } else { "标记未读" }.into(), ACCENT_BASH),
            },
            State::Thinking => (if en { "Thinking" } else { "思考中" }.into(), ACCENT_NL),
            State::ToolRunning => (if en { "Tool" } else { "执行工具" }.into(), ACCENT_NL),
            State::Running => (if en { "Running" } else { "运行中" }.into(), ACCENT_BASH),
            _ => (if en { "Read" } else { "已读 · 待命" }.into(), TEXT_MUTED),
        }
    }

    pub fn timestamp(&self) -> u64 {
        self.notice_time.unwrap_or(self.last_active_ms)
    }

    fn sort_key(&self) -> (u8, u8, u8, std::cmp::Reverse<u64>, u32) {
        let primary = match self.lane {
            Lane::Action => match self.activity {
                State::WaitingConfirm => 0,
                State::WaitingInput => 1,
                _ => 2,
            },
            Lane::Unread => self.notice_kind.map(Kind::priority).unwrap_or(4),
            Lane::Running => u8::from(!self.agent.is_agent()),
            Lane::Read => u8::from(!self.agent.is_agent()),
        };
        let secondary = match self.lane {
            Lane::Action => u8::from(!self.unread),
            Lane::Read => u8::from(!self.focused),
            _ => u8::from(!self.in_current_project),
        };
        let tertiary = u8::from(!self.in_current_project);
        (
            primary,
            secondary,
            tertiary,
            std::cmp::Reverse(self.timestamp()),
            self.pane.0,
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardSummary {
    pub approvals: usize,
    pub questions: usize,
    pub errors: usize,
    pub unread: usize,
    pub running: usize,
    pub read: usize,
}

impl BoardSummary {
    pub fn action_total(self) -> usize {
        self.approvals + self.questions + self.errors
    }
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub pane: PaneId,
    agent: AgentKind,
    pub kind: Kind,
    time: u64,
    unread: bool,
}

impl Notice {
    pub fn title(&self) -> String {
        format!(
            "{}  ·  {}{}",
            friendly_agent_name(self.agent),
            if super::i18n::is_en() { "Pane " } else { "面板 " },
            self.pane.0
        )
    }

    pub fn body(&self) -> String {
        self.kind.label()
    }
}

#[derive(Debug, Clone)]
struct Watch {
    agent: AgentKind,
    busy: bool,
    idle_since: Option<u64>,
    last: Option<Kind>,
}

#[derive(Debug, Default, Clone)]
pub struct Center {
    watches: HashMap<PaneId, Watch>,
    low: HashSet<AgentKind>,
    pub items: VecDeque<Notice>,
    pub open: bool,
    pub muted: bool,
    pub selected: usize,
    pub(super) popup_until: u64,
    pub view: ViewMode,
    pub scope: Scope,
    pub active_lane: Lane,
    pub lane_cursor: [usize; 4],
    pub read_expanded: bool,
    pub board: Vec<BoardCard>,
    manual_unread: HashSet<PaneId>,
    defer_auto_read: HashSet<PaneId>,
    last_focused: Option<PaneId>,
}

impl Center {
    pub fn observe(
        &mut self,
        id: PaneId,
        agent: AgentKind,
        state: State,
        now: u64,
    ) -> Option<Kind> {
        if !agent.is_agent() || state == State::Online {
            self.watches.remove(&id);
            return None;
        }
        let w = self.watches.entry(id).or_insert(Watch {
            agent,
            busy: false,
            idle_since: None,
            last: None,
        });
        if w.agent != agent {
            *w = Watch {
                agent,
                busy: false,
                idle_since: None,
                last: None,
            };
        }
        if state != State::Idle {
            w.idle_since = None;
        }
        let kind = match state {
            State::Thinking | State::Running | State::ToolRunning => {
                w.busy = true;
                w.last = None;
                return None;
            }
            State::Idle if w.busy => {
                if now.saturating_sub(*w.idle_since.get_or_insert(now)) < 1000 {
                    return None;
                }
                Kind::Ready
            }
            State::WaitingConfirm => Kind::Confirm,
            State::WaitingInput => Kind::Question,
            State::Error => Kind::Error,
            State::Exited(c) if c != 0 => Kind::Exit(c),
            State::Idle => {
                w.last = None;
                return None;
            }
            _ => return None,
        };
        w.busy = false;
        if w.last == Some(kind) {
            return None;
        }
        w.last = Some(kind);
        Some(kind)
    }

    pub fn quota(&mut self, agent: AgentKind, q: &QuotaInfo, now: u64) -> bool {
        if q.stale || q.windows.is_empty() {
            return false;
        }
        let low = q.windows.iter().any(|w| {
            w.used_percent >= 90
                && (w.resets_at_unix_sec <= 0 || w.resets_at_unix_sec > (now / 1000) as i64)
        });
        if low {
            self.low.insert(agent)
        } else {
            self.low.remove(&agent);
            false
        }
    }

    pub fn push(
        &mut self,
        pane: PaneId,
        agent: AgentKind,
        kind: Kind,
        now: u64,
        viewing: bool,
    ) -> bool {
        if self.open && !self.items.is_empty() {
            self.selected = (self.selected + 1).min(49);
        }
        self.items.push_front(Notice {
            pane,
            agent,
            kind,
            time: now,
            unread: !viewing,
        });
        self.items.truncate(50);
        let alert = !self.muted && !viewing;
        self.popup_until = if alert && !self.open { now + 4800 } else { 0 };
        alert
    }

    pub fn unread(&self, id: PaneId) -> bool {
        self.manual_unread.contains(&id) || self.items.iter().any(|n| n.unread && n.pane == id)
    }

    pub fn count(&self) -> usize {
        let notice_unread = self.items.iter().filter(|n| n.unread).count();
        let manual_extra = self
            .manual_unread
            .iter()
            .filter(|id| !self.items.iter().any(|n| n.unread && n.pane == **id))
            .count();
        notice_unread + manual_extra
    }

    /// 窗口聚焦且无浮层时调用：尊重用户对当前面板的“手动标记未读”，离开焦点再回来时才自动标已读。
    pub fn focus_read(&mut self, focused: PaneId) {
        if let Some(prev) = self.last_focused {
            if prev != focused {
                self.defer_auto_read.remove(&prev);
            }
        }
        self.last_focused = Some(focused);
        if !self.defer_auto_read.contains(&focused) {
            self.read(focused);
        }
    }

    pub fn read(&mut self, id: PaneId) {
        let mut changed = self.manual_unread.remove(&id);
        self.defer_auto_read.remove(&id);
        for n in &mut self.items {
            if n.pane == id && n.unread {
                n.unread = false;
                changed = true;
            }
        }
        if self.items.front().is_some_and(|n| n.pane == id) {
            self.popup_until = 0;
        }
        if changed {
            self.reclassify_board();
        }
    }

    pub fn toggle_read(&mut self, id: PaneId, is_focused: bool) -> bool {
        if self.unread(id) {
            self.read(id);
            false
        } else {
            self.manual_unread.insert(id);
            if is_focused {
                self.defer_auto_read.insert(id);
            }
            self.reclassify_board();
            true
        }
    }

    pub fn read_all(&mut self) {
        for n in &mut self.items {
            n.unread = false;
        }
        self.manual_unread.clear();
        self.defer_auto_read.clear();
        self.popup_until = 0;
        self.reclassify_board();
    }

    pub fn reset(&mut self, id: PaneId) {
        self.watches.remove(&id);
    }

    pub fn remove(&mut self, id: PaneId) {
        self.read(id);
        self.watches.remove(&id);
        self.items.retain(|n| n.pane != id);
        self.board.retain(|c| c.pane != id);
        self.step(0);
        self.clamp_board_cursors();
    }

    pub fn next(&self) -> Option<PaneId> {
        if let Some(id) = self
            .items
            .iter()
            .filter(|n| n.unread)
            .min_by_key(|n| n.kind.priority())
            .map(|n| n.pane)
        {
            return Some(id);
        }
        // 回退：优先选择看板中的阻塞态或手动标记未读的面板
        self.board
            .iter()
            .find(|c| c.lane == Lane::Action || c.unread)
            .map(|c| c.pane)
            .or_else(|| self.manual_unread.iter().copied().min())
    }

    pub fn step(&mut self, n: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(n)
            .min(self.items.len().saturating_sub(1));
    }

    pub fn open_board(&mut self) {
        self.open = true;
        self.popup_until = 0;
        self.selected = 0;
        self.focus_first_non_empty_lane();
    }

    pub fn toggle(&mut self) {
        if self.open {
            self.open = false;
        } else {
            self.open_board();
        }
    }

    pub fn expire(&mut self, now: u64) -> bool {
        if self.popup_until > 0 && now >= self.popup_until {
            self.popup_until = 0;
            true
        } else {
            false
        }
    }

    pub fn sync_board(&mut self, mut cards: Vec<BoardCard>) {
        let prev_pane = self.selected_pane();
        for card in &mut cards {
            let unread = self.unread(card.pane);
            let latest = self.latest_notice_for(card.pane);
            card.unread = unread;
            card.notice_kind = latest.map(|n| n.kind);
            card.notice_time = latest.map(|n| n.time);
            card.lane = BoardCard::classify(card.activity, unread);
        }
        cards.sort_by_key(BoardCard::sort_key);
        self.board = cards;
        self.restore_selection(prev_pane);
    }

    /// 供无头渲染测试在未经过 CockpitApp 时从 Registry 合成看板卡片。
    pub fn fallback_board_from_registry(
        &self,
        registry: &PaneRegistry,
        focused: PaneId,
        current_project: &str,
    ) -> Vec<BoardCard> {
        let mut cards: Vec<BoardCard> = registry
            .iter()
            .map(|rec| {
                let unread = self.unread(rec.id);
                let latest = self.latest_notice_for(rec.id);
                BoardCard {
                    pane: rec.id,
                    project: current_project.to_string(),
                    in_current_project: true,
                    focused: rec.id == focused,
                    hidden: false,
                    agent: rec.agent,
                    activity: rec.activity,
                    title: rec.display_title().to_string(),
                    model_name: rec.model_name.clone(),
                    context: rec.context.clone(),
                    last_active_ms: rec.last_active_ms,
                    unread,
                    notice_kind: latest.map(|n| n.kind),
                    notice_time: latest.map(|n| n.time),
                    lane: BoardCard::classify(rec.activity, unread),
                }
            })
            .collect();
        cards.sort_by_key(BoardCard::sort_key);
        cards
    }

    fn latest_notice_for(&self, id: PaneId) -> Option<&Notice> {
        self.items
            .iter()
            .filter(|n| n.pane == id && n.unread)
            .min_by_key(|n| n.kind.priority())
            .or_else(|| self.items.iter().find(|n| n.pane == id))
    }

    fn reclassify_board(&mut self) {
        let prev_pane = self.selected_pane();
        let notices: HashMap<PaneId, (bool, Option<Kind>, Option<u64>)> = self
            .board
            .iter()
            .map(|c| {
                let latest = self.latest_notice_for(c.pane);
                (
                    c.pane,
                    (
                        self.unread(c.pane),
                        latest.map(|n| n.kind),
                        latest.map(|n| n.time),
                    ),
                )
            })
            .collect();
        for card in &mut self.board {
            if let Some(&(unread, kind, time)) = notices.get(&card.pane) {
                card.unread = unread;
                card.notice_kind = kind;
                card.notice_time = time;
                card.lane = BoardCard::classify(card.activity, unread);
            }
        }
        self.board.sort_by_key(BoardCard::sort_key);
        self.restore_selection(prev_pane);
    }

    fn restore_selection(&mut self, prev_pane: Option<PaneId>) {
        if let Some(id) = prev_pane {
            let cur_cards = self.lane_cards(self.active_lane);
            if let Some(idx) = cur_cards.iter().position(|c| c.pane == id) {
                self.lane_cursor[self.active_lane.index()] = idx;
                self.clamp_board_cursors();
                return;
            }
        }
        self.clamp_board_cursors();
    }

    fn clamp_board_cursors(&mut self) {
        for lane in Lane::ALL {
            let len = self.lane_count(lane);
            let cur = &mut self.lane_cursor[lane.index()];
            if len == 0 {
                *cur = 0;
            } else if *cur >= len {
                *cur = len - 1;
            }
        }
    }

    fn focus_first_non_empty_lane(&mut self) {
        for lane in Lane::TOP {
            if self.lane_count(lane) > 0 {
                self.active_lane = lane;
                self.clamp_board_cursors();
                return;
            }
        }
        if self.lane_count(Lane::Read) > 0 {
            self.active_lane = Lane::Read;
            self.read_expanded = true;
        } else {
            self.active_lane = Lane::Action;
        }
        self.clamp_board_cursors();
    }

    fn card_in_scope(&self, card: &BoardCard) -> bool {
        self.scope == Scope::All || card.in_current_project
    }

    pub fn lane_cards(&self, lane: Lane) -> Vec<&BoardCard> {
        self.board
            .iter()
            .filter(|c| c.lane == lane && self.card_in_scope(c))
            .collect()
    }

    pub fn lane_count(&self, lane: Lane) -> usize {
        self.board
            .iter()
            .filter(|c| c.lane == lane && self.card_in_scope(c))
            .count()
    }

    #[cfg(test)]
    pub fn summary(&self) -> BoardSummary {
        summarize_cards(self.board.iter().filter(|c| self.card_in_scope(c)))
    }

    pub fn global_summary(&self) -> BoardSummary {
        summarize_cards(self.board.iter())
    }

    pub fn selected_pane(&self) -> Option<PaneId> {
        match self.view {
            ViewMode::Events => self.items.get(self.selected).map(|n| n.pane),
            ViewMode::Board => {
                let cards = self.lane_cards(self.active_lane);
                let idx = self.lane_cursor[self.active_lane.index()];
                cards
                    .get(idx)
                    .or_else(|| cards.first())
                    .map(|c| c.pane)
                    .or_else(|| {
                        Lane::ALL
                            .into_iter()
                            .find_map(|l| self.lane_cards(l).first().map(|c| c.pane))
                    })
            }
        }
    }

    pub fn active_row(&self) -> usize {
        match self.view {
            ViewMode::Events => self.selected,
            ViewMode::Board => self.lane_cursor[self.active_lane.index()],
        }
    }

    pub fn move_vertical(&mut self, delta: isize, wide: bool) {
        if self.view == ViewMode::Events {
            self.step(delta);
            return;
        }
        let lane = self.active_lane;
        let len = self.lane_count(lane);
        if wide && lane == Lane::Read {
            if delta < 0 {
                // 从已读抽屉按 k 回到上方非空栏
                let back = Lane::TOP
                    .into_iter()
                    .find(|&l| self.lane_count(l) > 0)
                    .unwrap_or(Lane::Action);
                self.active_lane = back;
                self.clamp_board_cursors();
            } else if len > 0 {
                let idx = self.lane_cursor[lane.index()];
                self.lane_cursor[lane.index()] = idx.saturating_add_signed(delta).min(len - 1);
            }
            return;
        }
        if len == 0 {
            if wide && delta > 0 && self.lane_count(Lane::Read) > 0 {
                self.active_lane = Lane::Read;
                self.read_expanded = true;
                self.lane_cursor[Lane::Read.index()] = 0;
            }
            return;
        }
        let cur = self.lane_cursor[lane.index()];
        if wide && delta > 0 && cur + 1 >= len && self.lane_count(Lane::Read) > 0 && self.read_expanded {
            self.active_lane = Lane::Read;
            self.lane_cursor[Lane::Read.index()] = 0;
            return;
        }
        self.lane_cursor[lane.index()] = cur.saturating_add_signed(delta).min(len - 1);
    }

    pub fn move_horizontal(&mut self, delta: isize, wide: bool) {
        if self.view == ViewMode::Events || delta == 0 {
            return;
        }
        // 宽屏展开底部已读抽屉时，h/l 在已读卡片之间横向切换
        if wide && self.active_lane == Lane::Read {
            let len = self.lane_count(Lane::Read);
            if len > 0 {
                let cur = self.lane_cursor[Lane::Read.index()];
                self.lane_cursor[Lane::Read.index()] =
                    cur.saturating_add_signed(delta).min(len - 1);
            }
            return;
        }
        let max_idx = if wide { 2 } else { 3 };
        let next = (self.active_lane.index() as isize + delta).clamp(0, max_idx as isize) as usize;
        self.active_lane = Lane::from_index(next);
        if self.active_lane == Lane::Read {
            self.read_expanded = true;
        }
        self.clamp_board_cursors();
    }

    pub fn cycle_lane(&mut self, backwards: bool) {
        if self.view == ViewMode::Events {
            self.step(if backwards { -1 } else { 1 });
            return;
        }
        let step = if backwards { 3 } else { 1 };
        let cur = self.active_lane.index();
        for offset in 1..=4 {
            let cand = Lane::from_index((cur + offset * step) % 4);
            if self.lane_count(cand) > 0 || offset == 4 {
                self.select_lane(cand);
                return;
            }
        }
    }

    pub fn select_lane(&mut self, lane: Lane) {
        self.view = ViewMode::Board;
        self.active_lane = lane;
        if lane == Lane::Read {
            self.read_expanded = true;
        }
        self.clamp_board_cursors();
    }

    pub fn jump_edge(&mut self, end: bool) {
        match self.view {
            ViewMode::Events => {
                self.selected = if end {
                    self.items.len().saturating_sub(1)
                } else {
                    0
                };
            }
            ViewMode::Board => {
                let len = self.lane_count(self.active_lane);
                self.lane_cursor[self.active_lane.index()] = if end {
                    len.saturating_sub(1)
                } else {
                    0
                };
            }
        }
    }

    pub fn half_page(&mut self, down: bool, wide: bool) {
        self.move_vertical(if down { 4 } else { -4 }, wide);
    }

    pub fn toggle_scope(&mut self) {
        self.scope = match self.scope {
            Scope::All => Scope::Current,
            Scope::Current => Scope::All,
        };
        if self.lane_count(self.active_lane) == 0 {
            self.focus_first_non_empty_lane();
        } else {
            self.clamp_board_cursors();
        }
    }

    pub fn toggle_read_drawer(&mut self) {
        self.read_expanded = !self.read_expanded;
        if self.read_expanded && self.lane_count(Lane::Read) > 0 && self.lane_count(self.active_lane) == 0 {
            self.active_lane = Lane::Read;
        } else if !self.read_expanded && self.active_lane == Lane::Read {
            self.active_lane = Lane::TOP
                .into_iter()
                .find(|&l| self.lane_count(l) > 0)
                .unwrap_or(Lane::Action);
        }
        self.clamp_board_cursors();
    }

    pub fn toggle_view(&mut self) {
        self.view = match self.view {
            ViewMode::Board => ViewMode::Events,
            ViewMode::Events => ViewMode::Board,
        };
        if self.view == ViewMode::Events {
            self.step(0);
        } else if self.lane_count(self.active_lane) == 0 {
            self.focus_first_non_empty_lane();
        }
    }
}

pub fn summarize_cards<'a>(cards: impl Iterator<Item = &'a BoardCard>) -> BoardSummary {
    let mut s = BoardSummary::default();
    for c in cards {
        match c.lane {
            Lane::Action => match c.activity {
                State::WaitingConfirm => s.approvals += 1,
                State::WaitingInput => s.questions += 1,
                _ => s.errors += 1,
            },
            Lane::Unread => s.unread += 1,
            Lane::Running => s.running += 1,
            Lane::Read => s.read += 1,
        }
    }
    s
}

// 使用独立线程等待桌面按钮，避免阻塞渲染或占用推理运行时。
pub fn desktop(n: Notice, proxy: winit::event_loop::EventLoopProxy<super::controller::UserEvent>) {
    let _ = std::thread::Builder::new()
        .name("nlsh-notify".into())
        .spawn(move || {
            let result = std::process::Command::new("timeout")
                .args([
                    "15s",
                    "notify-send",
                    "-a",
                    "nlsh",
                    "-t",
                    "8000",
                    "-A",
                    "open=打开面板",
                    "--",
                ])
                .arg(n.title())
                .arg(n.body())
                .output();
            match result {
                Ok(out) if out.stdout.starts_with(b"open") => {
                    let _ = proxy.send_event(super::controller::UserEvent::Notice(n.pane));
                }
                Ok(out) if out.status.success() || out.status.code() == Some(124) => {}
                _ => tracing::debug!("桌面通知不可用，保留应用内提醒"),
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    const PI: AgentKind = AgentKind::Pi;
    const P: PaneId = PaneId(1);

    fn card(id: u32, project: &str, current: bool, agent: AgentKind, activity: State, ts: u64) -> BoardCard {
        BoardCard {
            pane: PaneId(id),
            project: project.into(),
            in_current_project: current,
            focused: false,
            hidden: false,
            agent,
            activity,
            title: format!("任务 {id}"),
            model_name: "sonnet-4".into(),
            context: ContextUsage::default(),
            last_active_ms: ts,
            unread: false,
            notice_kind: None,
            notice_time: None,
            lane: Lane::Read,
        }
    }

    #[test]
    fn stable_return_to_editor_only() {
        let mut c = Center::default();
        for (now, state) in [
            (0, State::Idle),
            (2000, State::Idle),
            (3000, State::Thinking),
            (4000, State::Idle),
            (4500, State::Running),
            (5000, State::ToolRunning),
            (6000, State::Idle),
            (6900, State::Idle),
        ] {
            assert_eq!(c.observe(P, PI, state, now), None);
        }
        assert_eq!(c.observe(P, PI, State::Idle, 7000), Some(Kind::Ready));
        assert_eq!(c.observe(P, PI, State::Idle, 8000), None);
        assert_eq!(c.observe(P, AgentKind::Shell, State::Error, 9000), None);
    }

    #[test]
    fn duplicate_prompts_and_failed_turns() {
        let mut c = Center::default();
        for (state, kind) in [
            (State::WaitingConfirm, Kind::Confirm),
            (State::WaitingInput, Kind::Question),
            (State::Error, Kind::Error),
            (State::Exited(3), Kind::Exit(3)),
        ] {
            assert_eq!(c.observe(P, PI, state, 0), Some(kind));
            assert_eq!(c.observe(P, PI, state, 1000), None);
            assert_eq!(c.observe(P, PI, State::Idle, 2000), None);
            assert_eq!(c.observe(P, PI, State::Idle, 5000), None);
        }
    }

    #[test]
    fn mute_viewed_and_jump_priority() {
        let mut c = Center::default();
        assert!(!c.push(P, PI, Kind::Ready, 0, true));
        assert_eq!(c.count(), 0);
        assert!(c.push(P, PI, Kind::Confirm, 100, false));
        c.muted = true;
        assert!(!c.push(PaneId(2), PI, Kind::Ready, 200, false));
        assert_eq!(c.count(), 2);
        assert_eq!(c.next(), Some(P));
        c.remove(P);
        assert_eq!(c.next(), Some(PaneId(2)));
        c.read_all();
        assert_eq!(c.next(), None);
    }

    #[test]
    fn quota_threshold_and_reset() {
        let mut c = Center::default();
        let mut q = QuotaInfo::default();
        q.windows.push(nlsh_core::QuotaWindow {
            label: "day".into(),
            used_percent: 91,
            window_minutes: 1440,
            resets_at_unix_sec: 10,
        });
        q.stale = true;
        assert!(!c.quota(PI, &q, 0));
        q.stale = false;
        assert!(c.quota(PI, &q, 0));
        assert!(!c.quota(PI, &q, 10));
        assert!(!c.quota(PI, &q, 11000));
        q.windows[0].resets_at_unix_sec = 100;
        assert!(c.quota(PI, &q, 12000));
    }

    #[test]
    fn board_lanes_vim_navigation_and_manual_unread() {
        let mut c = Center::default();
        c.push(PaneId(2), AgentKind::Claude, Kind::Confirm, 1000, false);
        c.push(PaneId(3), AgentKind::Codex, Kind::Ready, 2000, false);
        c.sync_board(vec![
            card(1, "nlsh-gui", true, AgentKind::Shell, State::Idle, 500),
            card(2, "nlsh-gui", true, AgentKind::Claude, State::WaitingConfirm, 1000),
            card(3, "api", false, AgentKind::Codex, State::Idle, 2000),
            card(4, "nlsh-gui", true, AgentKind::Agy, State::WaitingInput, 1500),
            card(5, "web", false, AgentKind::Pi, State::Thinking, 1800),
        ]);

        let sum = c.summary();
        assert_eq!(sum.approvals, 1);
        assert_eq!(sum.questions, 1);
        assert_eq!(sum.unread, 1);
        assert_eq!(sum.running, 1);
        assert_eq!(sum.read, 1);

        // 打开看板默认落在最高优的 Action 栏，且待审批排在待回答前
        c.open_board();
        assert_eq!(c.active_lane, Lane::Action);
        assert_eq!(c.selected_pane(), Some(PaneId(2)));

        // Vim j / k / g / G
        c.move_vertical(1, true);
        assert_eq!(c.selected_pane(), Some(PaneId(4)));
        c.jump_edge(false);
        assert_eq!(c.selected_pane(), Some(PaneId(2)));
        c.jump_edge(true);
        assert_eq!(c.selected_pane(), Some(PaneId(4)));

        // Vim l / h 跨栏移动
        c.move_horizontal(1, true);
        assert_eq!(c.active_lane, Lane::Unread);
        assert_eq!(c.selected_pane(), Some(PaneId(3)));
        c.move_horizontal(1, true);
        assert_eq!(c.active_lane, Lane::Running);
        assert_eq!(c.selected_pane(), Some(PaneId(5)));
        c.move_horizontal(-2, true);
        assert_eq!(c.active_lane, Lane::Action);

        // 即使把待审批标为已读，只要状态仍为 WaitingConfirm，仍留在 Action 栏
        assert!(!c.toggle_read(PaneId(2), false));
        assert!(!c.unread(PaneId(2)));
        assert_eq!(c.lane_count(Lane::Action), 2);

        // 手动把已读空闲面板 p1 标为未读（聚焦态延迟自动消未读）
        assert!(c.toggle_read(PaneId(1), true));
        assert!(c.unread(PaneId(1)));
        assert_eq!(c.lane_count(Lane::Unread), 2);
        c.focus_read(PaneId(1));
        assert!(c.unread(PaneId(1))); // 仍保持未读
        c.focus_read(PaneId(2)); // 离开 p1
        c.focus_read(PaneId(1)); // 再次切回 p1 -> 自动标为已读
        assert!(!c.unread(PaneId(1)));

        // 工程筛选：仅当前工程
        c.toggle_scope();
        assert_eq!(c.scope, Scope::Current);
        assert_eq!(c.lane_count(Lane::Unread), 0); // p3 属于 api 工程
        assert_eq!(c.lane_count(Lane::Running), 0); // p5 属于 web 工程
        assert_eq!(c.lane_count(Lane::Action), 2);
    }
}
