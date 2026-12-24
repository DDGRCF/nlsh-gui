use nlsh_core::{AgentActivity, AgentKind};

pub const BG_L0: u32 = 0x0B0D12;
pub const BG_PANE_UNFOCUSED: u32 = 0x0F1219;
pub const BG_L1: u32 = 0x12161F;
pub const BG_L1_FOCUSED: u32 = 0x151A25;
pub const BG_L2: u32 = 0x1A202D;
pub const BG_L3: u32 = 0x212838;
pub const BG_HOVER: u32 = 0x2A3245;

pub const TEXT_PRIMARY: u32 = 0xEAEEF5;
pub const TEXT_SECONDARY: u32 = 0xA8B2C5;
pub const TEXT_MUTED: u32 = 0x7E89A0;
pub const BORDER_SUBTLE: u32 = 0x242A3A;
pub const BORDER_STRONG: u32 = 0x394258;
pub const SELECTION_BG: u32 = 0x6B95F6;

pub const ACCENT_PRIMARY: u32 = 0x6B95F6;
pub const ACCENT_NL: u32 = 0xA78BFA;
pub const ACCENT_BASH: u32 = 0x60A5FA;
pub const ACCENT_SPAWN: u32 = 0x34D399;

pub const STATUS_GREEN: u32 = 0x4ADE80;
pub const STATUS_AMBER: u32 = 0xEAB308;
pub const STATUS_ORANGE: u32 = 0xF59E0B;
pub const STATUS_RED: u32 = 0xF87171;
pub const STATUS_MUTED: u32 = 0x7E89A0;

pub const TOP_BAR_H: f32 = 34.0;
pub const PANE_HEADER_H: f32 = 32.0;
#[allow(dead_code)]
pub const STACK_TAB_H: f32 = 28.0;
pub const PANE_GAP: f32 = 8.0;
pub const DOCK_H: f32 = 38.0 + 2.0 * PANE_GAP;
pub const DOCK_MINI_H: f32 = 22.0 + 2.0 * PANE_GAP;
pub const PANE_RADIUS: f32 = 10.0;
pub const SIDEBAR_EXPANDED_W: f32 = 252.0;
pub const SIDEBAR_SQUASHED_W: f32 = 40.0;

pub fn rgba_hex(hex: u32, alpha: f32) -> [f32; 4] {
    let r = ((hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (hex & 0xFF) as f32 / 255.0;
    [r, g, b, alpha]
}

pub fn rgba_u8(c: [u8; 4], alpha_mul: f32) -> [f32; 4] {
    [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        (c[3] as f32 / 255.0) * alpha_mul,
    ]
}

pub fn lerp_rgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let k = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
        a[3] + (b[3] - a[3]) * k,
    ]
}

pub fn lerp_hex(a: u32, b: u32, t: f32, alpha: f32) -> [f32; 4] {
    lerp_rgba(rgba_hex(a, alpha), rgba_hex(b, alpha), t)
}

pub fn quota_dot_color(percent: Option<u8>) -> u32 {
    match percent {
        None => STATUS_MUTED,
        Some(p) if p > 80 => STATUS_RED,
        Some(p) if p >= 60 => STATUS_AMBER,
        Some(_) => STATUS_GREEN,
    }
}

pub fn activity_color(act: AgentActivity) -> u32 {
    match act {
        AgentActivity::WaitingInput | AgentActivity::WaitingConfirm => STATUS_AMBER,
        AgentActivity::Error => STATUS_RED,
        AgentActivity::Thinking => ACCENT_NL,
        AgentActivity::Running | AgentActivity::ToolRunning => ACCENT_BASH,
        AgentActivity::Online => STATUS_MUTED,
        AgentActivity::Idle => STATUS_GREEN,
        AgentActivity::Exited(_) => STATUS_MUTED,
    }
}

pub fn agent_color(agent: AgentKind) -> u32 {
    agent.brand_color_hex()
}

pub fn focus_edge_color(agent: AgentKind) -> u32 {
    match agent {
        AgentKind::Shell => ACCENT_PRIMARY,
        other => agent_color(other),
    }
}
