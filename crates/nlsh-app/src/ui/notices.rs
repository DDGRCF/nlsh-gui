//! 通知只保存面板身份、事件与时间，不保存终端内容。
use super::cockpit::{friendly_agent_name, point_in_rect, text_y_centered, HitRegion, HitTarget, UiState};
use crate::render::{theme::*, DrawList, GlyphAtlas};
use nlsh_core::{AgentActivity as State, AgentKind, PaneId, QuotaInfo};
use std::collections::{HashMap, HashSet, VecDeque};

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
    fn priority(self) -> u8 {
        match self {
            Self::Confirm | Self::Question => 0,
            Self::Error | Self::Exit(_) => 1,
            Self::Quota => 2,
            Self::Ready => 3,
        }
    }
    fn color(self) -> u32 {
        match self {
            Self::Confirm | Self::Quota => STATUS_ORANGE,
            Self::Question => ACCENT_BASH,
            Self::Ready => STATUS_GREEN,
            _ => STATUS_RED,
        }
    }
    fn label(self) -> String {
        match self {
            Self::Confirm => "等待权限确认",
            Self::Question => "等待你的回答",
            Self::Error => "执行报错",
            Self::Exit(code) => return format!("异常退出 · 退出码 {code}"),
            Self::Quota => "额度使用已达 90%",
            Self::Ready => "本轮结束 · 等待输入",
        }
        .into()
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
            "{}  ·  面板 {}",
            friendly_agent_name(self.agent),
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
        self.items.iter().any(|n| n.unread && n.pane == id)
    }
    pub fn count(&self) -> usize {
        self.items.iter().filter(|n| n.unread).count()
    }
    pub fn read(&mut self, id: PaneId) {
        for n in &mut self.items {
            if n.pane == id {
                n.unread = false;
            }
        }
        if self.items.front().is_some_and(|n| n.pane == id) {
            self.popup_until = 0;
        }
    }
    pub fn reset(&mut self, id: PaneId) {
        self.watches.remove(&id);
    }
    pub fn remove(&mut self, id: PaneId) {
        self.read(id);
        self.watches.remove(&id);
        self.items.retain(|n| n.pane != id);
        self.step(0);
    }
    pub fn next(&self) -> Option<PaneId> {
        self.items
            .iter()
            .filter(|n| n.unread)
            .min_by_key(|n| n.kind.priority())
            .map(|n| n.pane)
    }
    pub fn step(&mut self, n: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(n)
            .min(self.items.len().saturating_sub(1));
    }
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.popup_until = 0;
        self.selected = 0;
    }
    pub fn expire(&mut self, now: u64) -> bool {
        if self.popup_until > 0 && now >= self.popup_until {
            self.popup_until = 0;
            true
        } else {
            false
        }
    }
}

pub fn render(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    now: u64,
) {
    let c = &ui.notices;
    if !c.open {
        if now >= c.popup_until || ui.help_overlay_open || ui.agent_menu_open {
            return;
        }
        let Some(n) = c.items.front() else { return };
        let w = (ui.width - 28.).min(292.);
        let x = ui.width - w - 14.;
        let y = TOP_BAR_H + 10.;
        let layer = draw.add_layer(None);
        layer.push_drop_shadow(x, y, w, 66., 10., 18., 8., rgba_hex(0, 0.52));
        layer.push_gradient_rect(
            x,
            y,
            w,
            66.,
            10.,
            rgba_hex(BG_L3, 0.99),
            rgba_hex(BG_L2, 0.99),
            1.,
            rgba_hex(BORDER_STRONG, 0.95),
            0.08,
        );
        layer.push_rounded_rect(x + 12., y + 14., 3., 38., 1.5, rgba_hex(n.kind.color(), 1.), 0., [0.; 4]);
        layer.push_text(
            atlas,
            &n.title(),
            x + 26.,
            y + 12.,
            12.,
            TEXT_PRIMARY,
            1.,
            false,
            true,
            Some(w - 36.),
        );
        layer.push_text(
            atlas,
            &n.body(),
            x + 26.,
            y + 35.,
            12.,
            n.kind.color(),
            1.,
            false,
            false,
            Some(w - 36.),
        );
        hits.push(HitRegion {
            rect: [x, y, w, 66.],
            target: HitTarget::NoticeJump(n.pane),
        });
        return;
    }
    hits.clear();
    let w = (ui.width - 32.).clamp(250., 464.);
    let visible = (((ui.height - 152.) / 49.).clamp(1., 8.) as usize).min(c.items.len().max(1));
    let h = 58. + 49. * visible as f32 + super::menu::FOOTER;
    let x = ((ui.width - w) * 0.5).floor();
    let y = ((ui.height - h) * 0.4 + ui.menu_motion.rise).floor();
    let layer = draw.add_layer(None);
    layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.48));
    layer.push_drop_shadow(x, y, w, h, 12., 28., 12., rgba_hex(0, 0.58));
    layer.push_gradient_rect(
        x,
        y,
        w,
        h,
        12.,
        rgba_hex(BG_L2, 1.),
        rgba_hex(BG_L1_FOCUSED, 1.),
        1.,
        rgba_hex(BORDER_STRONG, 0.95),
        0.08,
    );
    hits.push(HitRegion {
        rect: [x, y, w, h],
        target: HitTarget::NoticeArea,
    });
    let title = if c.count() == 0 {
        super::i18n::t("通知", "Notices").into()
    } else if super::i18n::is_en() {
        format!("Notices · {}", c.count())
    } else {
        format!("通知 · {}", c.count())
    };
    layer.push_text(
        atlas,
        &title,
        x + 18.,
        y + 13.,
        14.,
        TEXT_PRIMARY,
        1.,
        false,
        true,
        None,
    );
    let mute_lbl = if c.muted {
        super::i18n::t("免打扰", "Muted")
    } else {
        super::i18n::t("提醒中", "Alerts")
    };
    let mw = atlas.measure_text_width(mute_lbl, 11., false) + 16.;
    let mute_r = [x + w - mw - 14., y + 10., mw, 24.];
    let mute_hov = point_in_rect(ui.hover_pos, mute_r);
    layer.push_rounded_rect(
        mute_r[0],
        mute_r[1],
        mute_r[2],
        mute_r[3],
        6.,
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
        mute_r[0] + 8.,
        text_y_centered(mute_r[1], mute_r[3], 11.),
        11.,
        if c.muted {
            STATUS_ORANGE
        } else if mute_hov {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        },
        1.,
        false,
        false,
        None,
    );
    hits.push(HitRegion {
        rect: mute_r,
        target: HitTarget::NoticeMute,
    });
    layer.push_rect(x + 14., y + 41., w - 28., 1., rgba_hex(BORDER_SUBTLE, 0.75));
    let start = c
        .selected
        .saturating_sub(visible / 2)
        .min(c.items.len().saturating_sub(visible));
    if c.items.is_empty() {
        layer.push_text(
            atlas,
            super::i18n::t("暂无通知", "No notices"),
            x + 18.,
            y + 62.,
            12.,
            TEXT_SECONDARY,
            1.,
            false,
            false,
            None,
        );
    }
    for (i, n) in c.items.iter().enumerate().skip(start).take(visible) {
        let top = y + 46. + 49. * (i - start) as f32;
        let r = [x + 9., top, w - 18., 47.];
        if i == c.selected || point_in_rect(ui.hover_pos, r) {
            let row_y = top + if i == c.selected { ui.menu_motion.offset(i, i - start, visible, 49.) } else { 0. };
            layer.push_gradient_rect(
                r[0],
                row_y,
                r[2],
                47.,
                7.,
                if i == c.selected { rgba_hex(ACCENT_PRIMARY, 0.2) } else { rgba_hex(BG_HOVER, 0.72) },
                if i == c.selected { rgba_hex(ACCENT_PRIMARY, 0.11) } else { rgba_hex(BG_HOVER, 0.55) },
                if i == c.selected { 1. } else { 0. },
                if i == c.selected { rgba_hex(ACCENT_PRIMARY, 0.35) } else { [0.; 4] },
                if i == c.selected { 0.05 } else { 0. },
            );
            if i == c.selected {
                layer.push_rounded_rect(r[0] + 1., row_y + 9., 2.5, 29., 1.25, rgba_hex(ACCENT_PRIMARY, 0.95), 0., [0.; 4]);
            }
        }
        if n.unread {
            layer.push_rounded_rect(
                x + 19.,
                top + 20.,
                7.,
                7.,
                3.5,
                rgba_hex(n.kind.color(), 1.),
                0.,
                [0.; 4],
            );
        }
        layer.push_text(
            atlas,
            &n.title(),
            x + 36.,
            top + 6.,
            12.,
            TEXT_PRIMARY,
            1.,
            false,
            true,
            Some(w - 124.),
        );
        layer.push_text(
            atlas,
            &n.body(),
            x + 36.,
            top + 25.,
            11.5,
            n.kind.color(),
            1.,
            false,
            false,
            Some(w - 48.),
        );
        let mins = now.saturating_sub(n.time) / 60000;
        let ago = if mins == 0 {
            super::i18n::t("刚刚", "now").into()
        } else if mins < 60 {
            if super::i18n::is_en() { format!("{mins}m ago") } else { format!("{mins} 分钟前") }
        } else if super::i18n::is_en() {
            format!("{}h ago", mins / 60)
        } else {
            format!("{} 小时前", mins / 60)
        };
        layer.push_text(
            atlas,
            &ago,
            x + w - 78.,
            top + 15.,
            11.,
            TEXT_MUTED,
            1.,
            false,
            false,
            None,
        );
        hits.push(HitRegion {
            rect: r,
            target: HitTarget::NoticeJump(n.pane),
        });
    }
    super::menu::footer(layer, atlas, ui, hits, [x, y + h, w]);
}

impl Center {
    pub fn read_all(&mut self) {
        for n in &mut self.items {
            n.unread = false;
        }
        self.popup_until = 0;
    }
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
}
