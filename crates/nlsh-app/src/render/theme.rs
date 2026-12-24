use nlsh_core::{AgentActivity, AgentKind};
use std::sync::atomic::{AtomicUsize, Ordering};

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

#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
    pub id: &'static str,
    pub name: &'static str,
    pub light: bool,
    pub bg_l0: u32,
    pub bg_pane_unfocused: u32,
    pub bg_l1: u32,
    pub bg_l1_focused: u32,
    pub bg_l2: u32,
    pub bg_l3: u32,
    pub bg_hover: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub accent_primary: u32,
    pub accent_nl: u32,
    pub accent_bash: u32,
    pub accent_spawn: u32,
    pub status_green: u32,
    pub status_amber: u32,
    pub status_orange: u32,
    pub status_red: u32,
    pub term_fg: u32,
    /// ANSI 0..15: Black, Red, Green, Yellow, Blue, Magenta, Cyan, White + Bright 8..15
    pub ansi: [u32; 16],
}

pub const DEFAULT_TERM_FG: [u8; 4] = [0xE6, 0xED, 0xF3, 0xFF];
pub const DEFAULT_TERM_ANSI: [[u8; 4]; 16] = [
    [0x16, 0x1B, 0x22, 0xFF],
    [0xF8, 0x51, 0x49, 0xFF],
    [0x3F, 0xB9, 0x50, 0xFF],
    [0xD2, 0x99, 0x22, 0xFF],
    [0x58, 0xA6, 0xFF, 0xFF],
    [0xBC, 0x8C, 0xFF, 0xFF],
    [0x39, 0xC5, 0xCF, 0xFF],
    [0xB1, 0xBA, 0xC4, 0xFF],
    [0x6E, 0x76, 0x81, 0xFF],
    [0xFF, 0x7B, 0x72, 0xFF],
    [0x56, 0xD3, 0x64, 0xFF],
    [0xE3, 0xB3, 0x41, 0xFF],
    [0x79, 0xC0, 0xFF, 0xFF],
    [0xD2, 0xA8, 0xFF, 0xFF],
    [0x56, 0xD4, 0xDD, 0xFF],
    [0xF0, 0xF6, 0xFC, 0xFF],
];

pub const THEMES: &[ThemePalette] = &[
    // 0. Obsidian（默认精调版）
    ThemePalette {
        id: "obsidian",
        name: "Obsidian（默认）",
        light: false,
        bg_l0: BG_L0,
        bg_pane_unfocused: BG_PANE_UNFOCUSED,
        bg_l1: BG_L1,
        bg_l1_focused: BG_L1_FOCUSED,
        bg_l2: BG_L2,
        bg_l3: BG_L3,
        bg_hover: BG_HOVER,
        text_primary: TEXT_PRIMARY,
        text_secondary: TEXT_SECONDARY,
        text_muted: TEXT_MUTED,
        border_subtle: BORDER_SUBTLE,
        border_strong: BORDER_STRONG,
        accent_primary: ACCENT_PRIMARY,
        accent_nl: ACCENT_NL,
        accent_bash: ACCENT_BASH,
        accent_spawn: ACCENT_SPAWN,
        status_green: STATUS_GREEN,
        status_amber: STATUS_AMBER,
        status_orange: STATUS_ORANGE,
        status_red: STATUS_RED,
        term_fg: 0xE6EDF3,
        ansi: [
            0x161B22, 0xF85149, 0x3FB950, 0xD29922, 0x58A6FF, 0xBC8CFF, 0x39C5CF, 0xB1BAC4,
            0x6E7681, 0xFF7B72, 0x56D364, 0xE3B341, 0x79C0FF, 0xD2A8FF, 0x56D4DD, 0xF0F6FC,
        ],
    },
    // 1. Tokyo Night
    ThemePalette {
        id: "tokyo-night",
        name: "Tokyo Night",
        light: false,
        bg_l0: 0x13141C,
        bg_pane_unfocused: 0x161722,
        bg_l1: 0x1A1B26,
        bg_l1_focused: 0x1E2030,
        bg_l2: 0x24283B,
        bg_l3: 0x2B3048,
        bg_hover: 0x343A57,
        text_primary: 0xC8D3F5,
        text_secondary: 0x9AA5CE,
        text_muted: 0x737E9F,
        border_subtle: 0x292E42,
        border_strong: 0x414868,
        accent_primary: 0x7AA2F7,
        accent_nl: 0xBB9AF7,
        accent_bash: 0x7DCFFF,
        accent_spawn: 0x9ECE6A,
        status_green: 0x9ECE6A,
        status_amber: 0xE0AF68,
        status_orange: 0xFF9E64,
        status_red: 0xF7768E,
        term_fg: 0xC0CAF5,
        ansi: [
            0x15161E, 0xF7768E, 0x9ECE6A, 0xE0AF68, 0x7AA2F7, 0xBB9AF7, 0x7DCFFF, 0xA9B1D6,
            0x565F89, 0xFF899D, 0xB9F27C, 0xFFCB8B, 0x8DB0FF, 0xC0A6FF, 0xA4DAFF, 0xC8D3F5,
        ],
    },
    // 2. Catppuccin Mocha
    ThemePalette {
        id: "catppuccin-mocha",
        name: "Catppuccin Mocha",
        light: false,
        bg_l0: 0x11111B,
        bg_pane_unfocused: 0x181825,
        bg_l1: 0x1E1E2E,
        bg_l1_focused: 0x232336,
        bg_l2: 0x28283D,
        bg_l3: 0x313244,
        bg_hover: 0x3B3D54,
        text_primary: 0xCDD6F4,
        text_secondary: 0xBAC2DE,
        text_muted: 0x868CA8,
        border_subtle: 0x313244,
        border_strong: 0x45475A,
        accent_primary: 0x89B4FA,
        accent_nl: 0xCBA6F7,
        accent_bash: 0x74C7EC,
        accent_spawn: 0xA6E3A1,
        status_green: 0xA6E3A1,
        status_amber: 0xF9E2AF,
        status_orange: 0xFAB387,
        status_red: 0xF38BA8,
        term_fg: 0xCDD6F4,
        ansi: [
            0x45475A, 0xF38BA8, 0xA6E3A1, 0xF9E2AF, 0x89B4FA, 0xF5C2E7, 0x94E2D5, 0xBAC2DE,
            0x6C7086, 0xF38BA8, 0xA6E3A1, 0xF9E2AF, 0x89B4FA, 0xCBA6F7, 0x94E2D5, 0xCDD6F4,
        ],
    },
    // 3. Dracula
    ThemePalette {
        id: "dracula",
        name: "Dracula",
        light: false,
        bg_l0: 0x191A21,
        bg_pane_unfocused: 0x21222C,
        bg_l1: 0x282A36,
        bg_l1_focused: 0x2D303E,
        bg_l2: 0x343746,
        bg_l3: 0x3D4155,
        bg_hover: 0x44475A,
        text_primary: 0xF8F8F2,
        text_secondary: 0xC6CADB,
        text_muted: 0x8C95B8,
        border_subtle: 0x383B4E,
        border_strong: 0x525772,
        accent_primary: 0xBD93F9,
        accent_nl: 0xFF79C6,
        accent_bash: 0x8BE9FD,
        accent_spawn: 0x50FA7B,
        status_green: 0x50FA7B,
        status_amber: 0xF1FA8C,
        status_orange: 0xFFB86C,
        status_red: 0xFF5555,
        term_fg: 0xF8F8F2,
        ansi: [
            0x21222C, 0xFF5555, 0x50FA7B, 0xF1FA8C, 0xBD93F9, 0xFF79C6, 0x8BE9FD, 0xF8F8F2,
            0x6272A4, 0xFF6E6E, 0x69FF94, 0xFFFFA5, 0xD6ACFF, 0xFF92DF, 0xA4FFFF, 0xFFFFFF,
        ],
    },
    // 4. Nord
    ThemePalette {
        id: "nord",
        name: "Nord",
        light: false,
        bg_l0: 0x20242C,
        bg_pane_unfocused: 0x272C36,
        bg_l1: 0x2E3440,
        bg_l1_focused: 0x333A48,
        bg_l2: 0x3B4252,
        bg_l3: 0x434C5E,
        bg_hover: 0x4C566A,
        text_primary: 0xECEFF4,
        text_secondary: 0xC9D1DF,
        text_muted: 0x909DB3,
        border_subtle: 0x3E4656,
        border_strong: 0x525D73,
        accent_primary: 0x88C0D0,
        accent_nl: 0xB48EAD,
        accent_bash: 0x81A1C1,
        accent_spawn: 0xA3BE8C,
        status_green: 0xA3BE8C,
        status_amber: 0xEBCB8B,
        status_orange: 0xD08770,
        status_red: 0xBF616A,
        term_fg: 0xE5E9F0,
        ansi: [
            0x3B4252, 0xBF616A, 0xA3BE8C, 0xEBCB8B, 0x81A1C1, 0xB48EAD, 0x88C0D0, 0xE5E9F0,
            0x67748C, 0xD06F79, 0xB1D196, 0xF0D399, 0x88C0D0, 0xC895BF, 0x93CCDC, 0xECEFF4,
        ],
    },
    // 5. Gruvbox Dark
    ThemePalette {
        id: "gruvbox-dark",
        name: "Gruvbox Dark",
        light: false,
        bg_l0: 0x161819,
        bg_pane_unfocused: 0x1D2021,
        bg_l1: 0x282828,
        bg_l1_focused: 0x2F2E2D,
        bg_l2: 0x3C3836,
        bg_l3: 0x47423E,
        bg_hover: 0x504945,
        text_primary: 0xEBDBB2,
        text_secondary: 0xD5C4A1,
        text_muted: 0xA89984,
        border_subtle: 0x3E3A37,
        border_strong: 0x5B524C,
        accent_primary: 0x83A598,
        accent_nl: 0xD3869B,
        accent_bash: 0xFE8019,
        accent_spawn: 0xB8BB26,
        status_green: 0xB8BB26,
        status_amber: 0xFABD2F,
        status_orange: 0xFE8019,
        status_red: 0xFB4934,
        term_fg: 0xEBDBB2,
        ansi: [
            0x282828, 0xCC241D, 0x98971A, 0xD79921, 0x458588, 0xB16286, 0x689D6A, 0xA89984,
            0x928374, 0xFB4934, 0xB8BB26, 0xFABD2F, 0x83A598, 0xD3869B, 0x8EC07C, 0xEBDBB2,
        ],
    },
    // 6. Rosé Pine
    ThemePalette {
        id: "rose-pine",
        name: "Rosé Pine",
        light: false,
        bg_l0: 0x12101C,
        bg_pane_unfocused: 0x161421,
        bg_l1: 0x191724,
        bg_l1_focused: 0x1F1D2E,
        bg_l2: 0x26233A,
        bg_l3: 0x2F2B47,
        bg_hover: 0x393552,
        text_primary: 0xE0DEF4,
        text_secondary: 0xB6B2CE,
        text_muted: 0x8C87A6,
        border_subtle: 0x2A273E,
        border_strong: 0x464160,
        accent_primary: 0xC4A7E7,
        accent_nl: 0xEBBCBA,
        accent_bash: 0x9CCFD8,
        accent_spawn: 0x31748F,
        status_green: 0x9CCFD8,
        status_amber: 0xF6C177,
        status_orange: 0xEA9A97,
        status_red: 0xEB6F92,
        term_fg: 0xE0DEF4,
        ansi: [
            0x26233A, 0xEB6F92, 0x31748F, 0xF6C177, 0x9CCFD8, 0xC4A7E7, 0xEBBCBA, 0xE0DEF4,
            0x6E6A86, 0xEB6F92, 0x9CCFD8, 0xF6C177, 0x9CCFD8, 0xC4A7E7, 0xEBBCBA, 0xE0DEF4,
        ],
    },
    // 7. One Dark Pro
    ThemePalette {
        id: "one-dark",
        name: "One Dark Pro",
        light: false,
        bg_l0: 0x1A1D23,
        bg_pane_unfocused: 0x21252B,
        bg_l1: 0x282C34,
        bg_l1_focused: 0x2C313A,
        bg_l2: 0x323842,
        bg_l3: 0x3A404B,
        bg_hover: 0x434A56,
        text_primary: 0xE2E6EC,
        text_secondary: 0xABB2BF,
        text_muted: 0x828997,
        border_subtle: 0x363C47,
        border_strong: 0x4B5263,
        accent_primary: 0x61AFEF,
        accent_nl: 0xC678DD,
        accent_bash: 0x56B6C2,
        accent_spawn: 0x98C379,
        status_green: 0x98C379,
        status_amber: 0xE5C07B,
        status_orange: 0xD19A66,
        status_red: 0xE06C75,
        term_fg: 0xABB2BF,
        ansi: [
            0x282C34, 0xE06C75, 0x98C379, 0xE5C07B, 0x61AFEF, 0xC678DD, 0x56B6C2, 0xABB2BF,
            0x6B7280, 0xE88388, 0xA8CC8C, 0xDBAB79, 0x71BEF2, 0xD290E4, 0x66C2CD, 0xE2E6EC,
        ],
    },
    // 8. Everforest Dark
    ThemePalette {
        id: "everforest-dark",
        name: "Everforest",
        light: false,
        bg_l0: 0x1E2326,
        bg_pane_unfocused: 0x232A2E,
        bg_l1: 0x2B3339,
        bg_l1_focused: 0x313B41,
        bg_l2: 0x374145,
        bg_l3: 0x3E494E,
        bg_hover: 0x485459,
        text_primary: 0xD3C6AA,
        text_secondary: 0xB5AA93,
        text_muted: 0x8F9A93,
        border_subtle: 0x3C484D,
        border_strong: 0x526167,
        accent_primary: 0xA7C080,
        accent_nl: 0xD699B6,
        accent_bash: 0x7FBBB3,
        accent_spawn: 0x83C092,
        status_green: 0xA7C080,
        status_amber: 0xDBBC7F,
        status_orange: 0xE69875,
        status_red: 0xE67E80,
        term_fg: 0xD3C6AA,
        ansi: [
            0x343F44, 0xE67E80, 0xA7C080, 0xDBBC7F, 0x7FBBB3, 0xD699B6, 0x83C092, 0xD3C6AA,
            0x7A8478, 0xE67E80, 0xA7C080, 0xDBBC7F, 0x7FBBB3, 0xD699B6, 0x83C092, 0xE5DBC3,
        ],
    },
    // 9. Kanagawa Wave
    ThemePalette {
        id: "kanagawa",
        name: "Kanagawa Wave",
        light: false,
        bg_l0: 0x13131A,
        bg_pane_unfocused: 0x181820,
        bg_l1: 0x1F1F28,
        bg_l1_focused: 0x252530,
        bg_l2: 0x2A2A37,
        bg_l3: 0x333344,
        bg_hover: 0x3C3C51,
        text_primary: 0xDCD7BA,
        text_secondary: 0xB8B49B,
        text_muted: 0x8A877B,
        border_subtle: 0x303040,
        border_strong: 0x4A4A62,
        accent_primary: 0x7E9CD8,
        accent_nl: 0x957FB8,
        accent_bash: 0x7FB4CA,
        accent_spawn: 0x98BB6C,
        status_green: 0x98BB6C,
        status_amber: 0xE6C384,
        status_orange: 0xFFA066,
        status_red: 0xE46876,
        term_fg: 0xDCD7BA,
        ansi: [
            0x16161D, 0xC34043, 0x76946A, 0xC0A36E, 0x7E9CD8, 0x957FB8, 0x6A9589, 0xC8C093,
            0x727169, 0xE82424, 0x98BB6C, 0xE6C384, 0x7FB4CA, 0x938AA9, 0x7AA89F, 0xDCD7BA,
        ],
    },
    // 10. Catppuccin Latte（日间柔和浅色）
    ThemePalette {
        id: "catppuccin-latte",
        name: "Catppuccin Latte",
        light: true,
        bg_l0: 0xDCE0E8,
        bg_pane_unfocused: 0xE6E9EF,
        bg_l1: 0xEFF1F5,
        bg_l1_focused: 0xF7F8FB,
        bg_l2: 0xFFFFFF,
        bg_l3: 0xE6E9EF,
        bg_hover: 0xD7DCE5,
        text_primary: 0x2F3242,
        text_secondary: 0x4C4F69,
        text_muted: 0x6C6F85,
        border_subtle: 0xCCD0DA,
        border_strong: 0xACB0BE,
        accent_primary: 0x1E66F5,
        accent_nl: 0x8839EF,
        accent_bash: 0x04A5E5,
        accent_spawn: 0x40A02B,
        status_green: 0x2A7D1D,
        status_amber: 0x9E6200,
        status_orange: 0xC2510A,
        status_red: 0xC40D35,
        term_fg: 0x35384E,
        ansi: [
            0x5C5F77, 0xC40D35, 0x2E7D20, 0x9E6200, 0x1A5AD9, 0x9A2CB5, 0x0C747A, 0x6C6F85,
            0x5B5F75, 0xC40D35, 0x266B1A, 0x8C5600, 0x1A5AD9, 0x7A2ED6, 0x0A656B, 0x35384E,
        ],
    },
    // 11. Solarized Light（经典护眼暖纸浅色）
    ThemePalette {
        id: "solarized-light",
        name: "Solarized Light",
        light: true,
        bg_l0: 0xE6DFCB,
        bg_pane_unfocused: 0xEEE8D5,
        bg_l1: 0xF7F2E3,
        bg_l1_focused: 0xFDF6E3,
        bg_l2: 0xFFFDF5,
        bg_l3: 0xEEE8D5,
        bg_hover: 0xE2DAC5,
        text_primary: 0x073642,
        text_secondary: 0x475A61,
        text_muted: 0x657B83,
        border_subtle: 0xD8D0B8,
        border_strong: 0xBEB498,
        accent_primary: 0x268BD2,
        accent_nl: 0x6C71C4,
        accent_bash: 0x2AA198,
        accent_spawn: 0x6F8700,
        status_green: 0x4F6B00,
        status_amber: 0x8A6300,
        status_orange: 0xB84110,
        status_red: 0xC82825,
        term_fg: 0x2F4349,
        ansi: [
            0x073642, 0xC82825, 0x566E00, 0x8A6300, 0x1D70B0, 0x9E2266, 0x1B7C75, 0x586E75,
            0x4F636A, 0xB84110, 0x4A5E00, 0x7A5600, 0x1D70B0, 0x5559AD, 0x1B7C75, 0x073642,
        ],
    },
];

static ACTIVE_THEME: AtomicUsize = AtomicUsize::new(0);

pub fn active_index() -> usize {
    let idx = ACTIVE_THEME.load(Ordering::Relaxed);
    if idx < THEMES.len() { idx } else { 0 }
}

pub fn active() -> &'static ThemePalette {
    &THEMES[active_index()]
}

pub fn index_of(id: &str) -> usize {
    THEMES.iter().position(|t| t.id == id).unwrap_or(0)
}

pub fn set_active(id: &str) {
    ACTIVE_THEME.store(index_of(id), Ordering::Relaxed);
}

#[inline]
pub fn resolve(hex: u32) -> u32 {
    let idx = active_index();
    if idx == 0 {
        return hex;
    }
    let t = &THEMES[idx];
    match hex {
        BG_L0 => t.bg_l0,
        BG_PANE_UNFOCUSED => t.bg_pane_unfocused,
        BG_L1 => t.bg_l1,
        BG_L1_FOCUSED => t.bg_l1_focused,
        BG_L2 => t.bg_l2,
        BG_L3 => t.bg_l3,
        BG_HOVER => t.bg_hover,
        TEXT_PRIMARY => t.text_primary,
        TEXT_SECONDARY => t.text_secondary,
        TEXT_MUTED => t.text_muted,
        BORDER_SUBTLE => t.border_subtle,
        BORDER_STRONG => t.border_strong,
        ACCENT_PRIMARY => t.accent_primary,
        ACCENT_NL => t.accent_nl,
        ACCENT_BASH => t.accent_bash,
        ACCENT_SPAWN => t.accent_spawn,
        STATUS_GREEN => t.status_green,
        STATUS_AMBER => t.status_amber,
        STATUS_ORANGE => t.status_orange,
        STATUS_RED => t.status_red,
        _ => hex,
    }
}

/// 将终端默认前景色与 16 色 ANSI 语义色映射到当前主题。
#[inline]
pub fn resolve_term_fg(c: [u8; 4]) -> [u8; 4] {
    let idx = active_index();
    if idx == 0 {
        return c;
    }
    let t = &THEMES[idx];
    if c == DEFAULT_TERM_FG {
        return hex_to_u8(t.term_fg, c[3]);
    }
    for (i, &base) in DEFAULT_TERM_ANSI.iter().enumerate() {
        if c == base {
            return hex_to_u8(t.ansi[i], c[3]);
        }
    }
    c
}

#[inline]
fn hex_to_u8(hex: u32, a: u8) -> [u8; 4] {
    [
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
        a,
    ]
}

pub fn rgba_hex(hex: u32, alpha: f32) -> [f32; 4] {
    let t = active();
    let out_alpha = if hex == 0 && t.light { alpha * 0.36 } else { alpha };
    let h = resolve(hex);
    let r = ((h >> 16) & 0xFF) as f32 / 255.0;
    let g = ((h >> 8) & 0xFF) as f32 / 255.0;
    let b = (h & 0xFF) as f32 / 255.0;
    [r, g, b, out_alpha]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_unique_and_resolve_cleanly() {
        assert!(THEMES.len() >= 11);
        let mut ids = std::collections::HashSet::new();
        for t in THEMES {
            assert!(ids.insert(t.id), "duplicate theme id: {}", t.id);
        }
        let prev = active().id;
        set_active("tokyo-night");
        assert_eq!(active().id, "tokyo-night");
        assert_eq!(resolve(BG_L1), 0x1A1B26);
        assert_eq!(resolve_term_fg(DEFAULT_TERM_FG), [0xC0, 0xCA, 0xF5, 0xFF]);
        set_active("nonexistent-theme");
        assert_eq!(active().id, "obsidian");
        assert_eq!(resolve(BG_L1), BG_L1);
        set_active(prev);
    }
}
