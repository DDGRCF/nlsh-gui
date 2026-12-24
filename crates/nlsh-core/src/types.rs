use serde::{Deserialize, Serialize};
use std::fmt;

/// 一等支持的编码 Agent 与普通终端类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum AgentKind {
    #[default]
    Shell,
    Claude,
    Codex,
    Agy,
    Pi,
    OpenCode,
    External(&'static str),
}

impl AgentKind {
    pub fn all_agents() -> &'static [AgentKind] {
        static ALL:std::sync::OnceLock<Vec<AgentKind>>=std::sync::OnceLock::new();
        ALL.get_or_init(|| vec![
            AgentKind::Claude,
            AgentKind::Codex,
            AgentKind::Agy,
            AgentKind::Pi,
            AgentKind::OpenCode,
        ].into_iter().chain(crate::agents::registry().iter().map(|e|Self::External(&e.id))).collect())
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::builtin(s).or_else(||crate::agents::registry().iter().find(|e|e.id.eq_ignore_ascii_case(s.trim())||e.aliases.iter().any(|a|a.eq_ignore_ascii_case(s.trim()))).map(|e|Self::External(&e.id)))
    }

    pub(crate) fn builtin(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "shell" | "bash" | "zsh" | "sh" | "fish" | "terminal" | "终端" => Some(Self::Shell),
            "claude" | "claude-code" | "claudecode" | "克劳德" | "可劳德" => Some(Self::Claude),
            "codex" | "codex-cli" | "扣德克斯" | "口戴克斯" => Some(Self::Codex),
            "agy" | "antigravity" | "antigravity-cli" | "阿吉" | "小蓝" => Some(Self::Agy),
            "pi" | "omp" | "派" => Some(Self::Pi),
            "opencode" | "oc" | "open-code" | "开放代码" | "欧喷扣德" => {
                Some(Self::OpenCode)
            }
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
            Self::External(id) => id,
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Shell => "SHELL",
            Self::Claude => "CLAUDE",
            Self::Codex => "CODEX",
            Self::Agy => "AGY",
            Self::Pi => "PI",
            Self::OpenCode => "OPENCODE",
            Self::External(id) => id,
        }
    }

    pub fn short_badge(&self) -> &'static str {
        match self {
            Self::Shell => "$_",
            Self::Claude => "CL",
            Self::Codex => "CX",
            Self::Agy => "AG",
            Self::Pi => "PI",
            Self::OpenCode => "OC",
            Self::External(_) => "AI",
        }
    }

    pub fn symbol(&self, ascii: bool) -> &'static str {
        if ascii {
            return self.short_badge();
        }
        match self {
            Self::Shell => "$_",
            Self::Claude => "◆",
            Self::Codex => "◈",
            Self::Agy => "▲",
            Self::Pi => "π",
            Self::OpenCode => "◎",
            Self::External(_) => "◇",
        }
    }

    /// docs/04-ui-design.md 3.2 品牌强调色 (0xRRGGBB)
    pub fn brand_color_hex(&self) -> u32 {
        match self {
            Self::Shell => 0x8B949E,
            Self::Claude => 0xD97757,
            Self::Codex => 0x10A37F,
            Self::Agy => 0x4F8FF7,
            Self::Pi => 0xA371F7,
            Self::OpenCode => 0x2DD4BF,
            Self::External(_) => 0x66AACC,
        }
    }

    pub fn is_agent(&self) -> bool {
        !matches!(self, Self::Shell)
    }
}

impl fmt::Display for AgentKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 面板标识（p1, p2, ...）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PaneId(pub u32);

impl PaneId {
    pub fn parse(s: &str) -> Option<Self> {
        let t = s.trim();
        let rest = t.strip_prefix('p').or_else(|| t.strip_prefix('P'))?;
        if rest.is_empty() {
            return None;
        }
        let n = rest.parse::<u32>().ok()?;
        if n == 0 {
            return None;
        }
        Some(PaneId(n))
    }
}

impl fmt::Display for PaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "p{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpawnLayout {
    Current,
    Split,
    Stack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpawnMode {
    Interactive,
    Batch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiOp {
    Float,
    Tile,
    Focus,
    Zoom,
    Unzoom,
    Split,
    Close,
    Resize,
    Dock,
    Stack,
    Swap,
    Hide,
    Show,
    Rows,
    Columns,
    Spiral,
    MainStack,
    Grid,
    SidebarOn,
    SidebarOff,
    Files,
    Git,
    Notices,
    Mute,
    Unmute,
    ReadAll,
    Picker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Left,
    Right,
    Top,
    Bottom,
}

impl Region {
    pub fn target_center(&self) -> (f32, f32) {
        match self {
            Self::TopLeft => (0.0, 0.0),
            Self::TopRight => (1.0, 0.0),
            Self::BottomLeft => (0.0, 1.0),
            Self::BottomRight => (1.0, 1.0),
            Self::Left => (0.0, 0.5),
            Self::Right => (1.0, 0.5),
            Self::Top => (0.5, 0.0),
            Self::Bottom => (0.5, 1.0),
        }
    }

    pub fn split_side(&self) -> (Axis, bool) {
        // bool = true 表示放入 second（右侧或下侧）
        match self {
            Self::Left => (Axis::Vertical, false),
            Self::Right => (Axis::Vertical, true),
            Self::Top => (Axis::Horizontal, false),
            Self::Bottom => (Axis::Horizontal, true),
            Self::TopLeft => (Axis::Vertical, false),
            Self::TopRight => (Axis::Vertical, true),
            Self::BottomLeft => (Axis::Horizontal, true),
            Self::BottomRight => (Axis::Horizontal, true),
        }
    }

    pub fn zh_label(&self) -> &'static str {
        match self {
            Self::TopLeft => "左上",
            Self::TopRight => "右上",
            Self::BottomLeft => "左下",
            Self::BottomRight => "右下",
            Self::Left => "左侧",
            Self::Right => "右侧",
            Self::Top => "上方",
            Self::Bottom => "下方",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
    H,
    V,
}

impl Dir {
    pub fn axis(&self) -> Axis {
        match self {
            Self::Left | Self::Right | Self::V => Axis::Vertical,
            Self::Up | Self::Down | Self::H => Axis::Horizontal,
        }
    }

    /// 指向 second 半区（右或下）时为 true
    pub fn is_second_side(&self) -> bool {
        matches!(self, Self::Right | Self::Down | Self::V | Self::H)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Larger,
    Smaller,
    Equal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    /// 上下分割（横线分隔）
    Horizontal,
    /// 左右分割（竖线分隔）
    Vertical,
}

/// 归一化矩形 [0.0..=1.0]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalizedRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NormalizedRect {
    pub fn full() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        }
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    pub fn distance_sq(&self, tx: f32, ty: f32) -> f32 {
        let (cx, cy) = self.center();
        let dx = cx - tx;
        let dy = cy - ty;
        dx * dx + dy * dy
    }

    pub fn region_label(&self) -> &'static str {
        if self.w > 0.92 && self.h > 0.92 {
            return "full";
        }
        let (cx, cy) = self.center();
        let horiz = if cx < 0.38 {
            "left"
        } else if cx > 0.62 {
            "right"
        } else {
            "center"
        };
        let vert = if cy < 0.38 {
            "top"
        } else if cy > 0.62 {
            "bottom"
        } else {
            "mid"
        };
        match (vert, horiz) {
            ("top", "left") => "top_left",
            ("top", "right") => "top_right",
            ("bottom", "left") => "bottom_left",
            ("bottom", "right") => "bottom_right",
            ("mid", "left") => "left",
            ("mid", "right") => "right",
            ("top", "center") => "top",
            ("bottom", "center") => "bottom",
            _ => "center",
        }
    }

    pub fn zh_region_label(&self) -> &'static str {
        match self.region_label() {
            "full" => "全屏",
            "top_left" => "左上",
            "top_right" => "右上",
            "bottom_left" => "左下",
            "bottom_right" => "右下",
            "left" => "左",
            "right" => "右",
            "top" => "上",
            "bottom" => "下",
            _ => "中",
        }
    }
}

/// 二元焦点模型（多面板下 TuiSleep 不锁死全局）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    PaneTerminal(PaneId),
    CommandDock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Auto,
    ForceBash,
    ForceNl,
}

impl InputMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::ForceBash,
            Self::ForceBash => Self::ForceNl,
            Self::ForceNl => Self::Auto,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::ForceBash => "BASH",
            Self::ForceNl => "NL",
        }
    }
}

/// 面板 / Agent 运行态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentActivity {
    #[default]
    Idle,
    Online,
    Running,
    Thinking,
    ToolRunning,
    WaitingConfirm,
    WaitingInput,
    Error,
    Exited(i32),
}

impl AgentActivity {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Online => "unknown",
            Self::Running => "running",
            Self::Thinking => "thinking",
            Self::ToolRunning => "tool",
            Self::WaitingInput => "question",
            Self::WaitingConfirm => "confirm",
            Self::Error => "error",
            Self::Exited(_) => "exited",
        }
    }

    pub fn zh_label(&self) -> &'static str {
        match self {
            Self::Idle => "空闲",
            Self::Online => "状态未知",
            Self::Running => "运行中",
            Self::Thinking => "思考中",
            Self::ToolRunning => "执行工具",
            Self::WaitingInput => "待回答",
            Self::WaitingConfirm => "待确认",
            Self::Error => "含报错",
            Self::Exited(_) => "已退出",
        }
    }

    pub fn sort_priority(&self) -> u8 {
        match self {
            Self::WaitingConfirm | Self::WaitingInput => 0,
            Self::Error => 1,
            Self::Thinking => 2,
            Self::Running | Self::ToolRunning => 3,
            Self::Idle | Self::Online => 4,
            Self::Exited(_) => 5,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContextUsage {
    pub used_tokens: u64,
    /// 0 表示窗口上限未知（UI 只展示绝对 token 数，不猜测百分比）
    pub max_tokens: u64,
    pub percent: Option<u8>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: Option<f64>,
}

impl ContextUsage {
    pub fn compute_percent(used: u64, max: u64) -> Option<u8> {
        if max == 0 {
            return None;
        }
        let pct = ((used as f64) * 100.0 / (max as f64)).round();
        Some(pct.clamp(0.0, 100.0) as u8)
    }

    pub fn format_compact(&self) -> String {
        if let Some(p) = self.percent {
            format!("{p}%")
        } else if self.used_tokens > 0 {
            format_tokens_compact(self.used_tokens)
        } else {
            "—".to_string()
        }
    }
}

pub fn format_tokens_compact(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuotaWindow {
    pub label: String,
    pub used_percent: u8,
    pub window_minutes: u64,
    pub resets_at_unix_sec: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaInfo {
    pub provider: AgentKind,
    pub plan: String,
    pub windows: Vec<QuotaWindow>,
    pub summary: String,
    pub updated_unix_ms: i64,
    pub stale: bool,
}

impl Default for QuotaInfo {
    fn default() -> Self {
        Self {
            provider: AgentKind::Shell,
            plan: String::new(),
            windows: Vec::new(),
            summary: String::new(),
            updated_unix_ms: 0,
            stale: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EnvSnapshot {
    pub cwd: String,
    pub files: Vec<String>,
    pub file_count: Option<usize>,
    pub last_exit: Option<i32>,
    pub last_tail: Vec<String>,
}
