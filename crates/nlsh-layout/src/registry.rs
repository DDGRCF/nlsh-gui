use nlsh_core::{AgentActivity, AgentKind, ContextUsage, NormalizedRect, PaneId};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct PaneRecord {
    pub id: PaneId,
    pub cwd: String,
    pub ls_preview: Vec<String>,
    pub agent: AgentKind,
    pub activity: AgentActivity,
    pub model_name: String,
    pub thinking: String,
    pub context: ContextUsage,
    pub l1_title: String,
    pub manual_title: Option<String>,
    pub session_title: Option<String>,
    pub last_active_ms: u64,
    pub last_output_ms: u64,
    pub is_alt_screen: bool,
    pub pid: Option<u32>,
    pub command_running: bool,
    pub command_epoch: u64,
    pub last_exit_code: Option<i32>,
}

impl PaneRecord {
    pub fn new(id: PaneId, cwd: String) -> Self {
        let now = now_unix_ms();
        Self {
            id,
            cwd,
            ls_preview: Vec::new(),
            agent: AgentKind::Shell,
            activity: AgentActivity::Idle,
            model_name: String::new(),
            thinking: String::new(),
            context: ContextUsage::default(),
            l1_title: "新终端会话".into(),
            manual_title: None,
            session_title: None,
            last_active_ms: now,
            last_output_ms: now,
            is_alt_screen: false,
            pid: None,
            command_running: false,
            command_epoch: 0,
            last_exit_code: None,
        }
    }

    pub fn set_terminal_title(&mut self, title: &str) {
        self.l1_title = nlsh_core::native_title(title).unwrap_or_else(|| {
            format!("{} 会话", self.agent.display_name())
        });
    }

    pub fn display_title(&self) -> &str {
        self.manual_title.as_deref().or(self.session_title.as_deref()).unwrap_or(&self.l1_title)
    }

    pub fn is_busy_interactive(&self) -> bool {
        self.is_alt_screen
            || (self.agent.is_agent() && !matches!(self.activity, AgentActivity::Exited(_)))
    }

    pub fn active_age_short(&self, now_ms: u64) -> String {
        let diff_s = now_ms.saturating_sub(self.last_active_ms) / 1000;
        if diff_s < 60 {
            format!("{diff_s}s")
        } else if diff_s < 3600 {
            format!("{}m", diff_s / 60)
        } else {
            format!("{}h", diff_s / 3600)
        }
    }
}

#[derive(Debug, Default)]
pub struct PaneRegistry {
    panes: HashMap<PaneId, PaneRecord>,
}

impl PaneRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, rec: PaneRecord) {
        self.panes.insert(rec.id, rec);
    }

    pub fn remove(&mut self, id: PaneId) -> Option<PaneRecord> {
        self.panes.remove(&id)
    }

    pub fn get(&self, id: PaneId) -> Option<&PaneRecord> {
        self.panes.get(&id)
    }

    pub fn get_mut(&mut self, id: PaneId) -> Option<&mut PaneRecord> {
        self.panes.get_mut(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &PaneRecord> {
        self.panes.values()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut PaneRecord> {
        self.panes.values_mut()
    }

    /// 返回 Top-N 活跃面板（按运行态优先级、是否聚焦、最近活跃时间排序）
    pub fn sorted_top(&self, limit: usize, focused: PaneId) -> Vec<&PaneRecord> {
        let mut items: Vec<&PaneRecord> = self.panes.values().collect();
        items.sort_by(|a, b| {
            let prio_a = a.activity.sort_priority();
            let prio_b = b.activity.sort_priority();
            prio_a
                .cmp(&prio_b)
                .then_with(|| (b.id == focused).cmp(&(a.id == focused)))
                .then_with(|| b.last_active_ms.cmp(&a.last_active_ms))
                .then_with(|| a.id.cmp(&b.id))
        });
        items.truncate(limit);
        items
    }

    /// 格式化为段 2 环境层的 PANES 上下文块（Top-8）
    pub fn format_panes_prompt(
        &self,
        focused: PaneId,
        rects: &HashMap<PaneId, NormalizedRect>,
    ) -> String {
        let top = self.sorted_top(8, focused);
        let mut out = String::from("PANES:\n");
        for p in top {
            let star = if p.id == focused { "*" } else { "" };
            let region = rects
                .get(&p.id)
                .map(|r| r.region_label())
                .unwrap_or("hidden");
            let ctx = p.context.format_compact();
            let title: String = p.display_title().chars().take(24).collect();
            out.push_str(&format!(
                "{}{}({},{},{},{}): {}\n",
                p.id,
                star,
                region,
                p.activity.label(),
                p.agent.as_str(),
                ctx,
                title
            ));
        }
        out
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_title_updates_behind_manual_override() {
        let mut p = PaneRecord::new(PaneId(1), ".".into());
        p.agent = AgentKind::Codex;
        p.set_terminal_title("  编译\n检查  ");
        assert_eq!(p.display_title(), "编译 检查");
        p.manual_title = Some("手工".into());
        p.session_title = Some("会话改名".into());
        assert_eq!(p.display_title(), "手工");
        p.manual_title = None;
        assert_eq!(p.display_title(), "会话改名");
        p.session_title = None;
        assert_eq!(p.display_title(), "编译 检查");
    }

    #[test]
    fn registry_formats_top8_prompt() {
        let mut reg = PaneRegistry::new();
        let mut p1 = PaneRecord::new(PaneId(1), "/tmp/a".into());
        p1.session_title = Some("编译工作区".into());
        let mut p2 = PaneRecord::new(PaneId(2), "/tmp/b".into());
        p2.agent = AgentKind::Claude;
        p2.activity = AgentActivity::Thinking;
        p2.context.used_tokens = 84_000;
        p2.context.max_tokens = 200_000;
        p2.context.percent = Some(42);
        p2.session_title = Some("排查auth报错".into());
        p2.last_output_ms = 1_000;

        reg.insert(p1);
        reg.insert(p2);

        let mut rects = HashMap::new();
        rects.insert(
            PaneId(1),
            NormalizedRect {
                x: 0.0,
                y: 0.0,
                w: 0.5,
                h: 1.0,
            },
        );
        rects.insert(
            PaneId(2),
            NormalizedRect {
                x: 0.5,
                y: 0.0,
                w: 0.5,
                h: 1.0,
            },
        );

        let prompt = reg.format_panes_prompt(PaneId(1), &rects);
        assert!(prompt.contains("p1*(left,idle,shell,—): 编译工作区"));
        assert!(prompt.contains("p2(right,thinking,claude,42%): 排查auth报错"));

    }
}
