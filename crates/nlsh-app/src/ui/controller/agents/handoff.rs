use crate::ui::project_ui::{Editor, Handoff};
use crate::ui::controller::*;
use anyhow::{ensure, Context};
use nlsh_telemetry::history::{self, Reference};
use nlsh_telemetry::AgentProcessBinding;
use std::os::unix::fs::PermissionsExt;

fn excerpt(s: &str, n: usize) -> String {
    let text = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = text.chars().filter(|c| {
        !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
    });
    let mut result: String = chars.by_ref().take(n).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

pub(in crate::ui::controller) fn parse<'a>(text: &'a str) -> Option<(&'a str, &'a str)> {
    let t = text
        .trim()
        .trim_end_matches(['。', '！', '!'])
        .trim_start_matches("请")
        .trim_start_matches("帮我")
        .trim();
    let source = |s: &'a str| {
        s.trim()
            .trim_end_matches("的工作")
            .trim_end_matches("的任务")
            .trim()
    };
    for sep in ["交接给", "移交给", "转交给", "交给", "交接到", "转给"] {
        if let Some((from, to)) = t.split_once(sep) {
            let from = source(from.trim_start_matches(['把', '将']));
            return Some((
                from,
                to.trim()
                    .trim_end_matches("接着处理")
                    .trim_end_matches("继续处理")
                    .trim_end_matches("接手")
                    .trim_end_matches("继续")
                    .trim(),
            ));
        }
    }
    if let Some((to, from)) = t.strip_prefix("让").unwrap_or(t).split_once("接手") {
        return Some((source(from), to.trim()));
    }
    None
}

fn targets(source: AgentKind) -> impl Iterator<Item = AgentKind> {
    AgentKind::all_agents()
        .iter()
        .copied()
        .filter(move |a| *a != source)
        .chain(std::iter::once(source))
}

pub(in crate::ui::controller) fn binding(rec: &PaneRecord) -> Result<AgentProcessBinding> {
    let mut b = nlsh_telemetry::resolve_pane_binding(
        rec.pid.context("无法确认终端进程")?,
        &rec.cwd,
        &nlsh_core::config::home_dir(),
    );
    ensure!(
        b.agent.is_some() && b.agent_pid.is_some(),
        "请先选择正在运行的 Agent 面板"
    );
    ensure!(b.live_cwd.is_some(), "无法获取工作目录");
    if b.agent == Some(AgentKind::OpenCode) {
        b.session_id = history::exact_opencode(
            b.opencode_db_path
                .as_deref()
                .context("未找到 OpenCode 数据库")?,
            b.live_cwd.as_deref().unwrap(),
            b.agent_pid.unwrap(),
        )?;
    }
    Ok(b)
}

impl CockpitApp {
    fn inherited_refs(&self, id: PaneId, binding: &AgentProcessBinding) -> &[Reference] {
        let sources = &self.panes[&id].pty.sources;
        // A shell may start an unrelated agent after the original recipient exits.
        if sources.is_empty() {
            return &[];
        }
        let Some(pid) = binding.agent_pid else {
            return &[];
        };
        let Ok(env) = std::fs::read(format!("/proc/{pid}/environ")) else {
            return &[];
        };
        let Some(raw) = env
            .split(|c| *c == 0)
            .find_map(|v| v.strip_prefix(b"NLSH_HANDOFF="))
        else {
            return &[];
        };
        if serde_json::to_vec(sources).as_deref().ok() == Some(raw) {
            sources
        } else {
            &[]
        }
    }

    fn source_binding(&self, id: PaneId) -> Result<AgentProcessBinding> {
        ensure!(self.layout.contains(id), "面板不在当前工程");
        ensure!(self.layout.pane_count() < 32, "工程面板已满");
        let rec = self.registry.get(id).context("面板已关闭")?;
        binding(rec)
    }
    pub(in crate::ui::controller) fn offer_handoff(
        &mut self,
        id: PaneId,
        target: Option<AgentKind>,
        note: &str,
    ) -> Result<String> {
        ensure!(
            self.ui.projects.editor.is_none()
                && !self.ui.inferring
                && self.ui.inline_banner.is_none(),
            "请先完成当前操作"
        );
        let binding = self.source_binding(id)?;
        let source = binding.agent.unwrap();
        let target = target.unwrap_or_else(|| targets(source).next().unwrap());
        ensure!(targets(source).any(|a| a == target), "请选择 Agent");
        ensure!(note.chars().count() <= 640, "交接说明最多 640 字");
        let draft = excerpt(note, 640);
        let reference = Reference::capture(&binding)?;
        let session_id = reference.session_id.clone();
        let inherited = self
            .inherited_refs(id, &binding)
            .iter()
            .filter(|r| r.agent != source || r.session_id != session_id)
            .count();
        let mut e = Editor::new(Some(id), draft);
        e.replace = false;
        e.handoff = Some(Handoff {
            source: reference,
            inherited,
            binding,
            target,
            project: self.ui.projects.current.clone(),
            scroll: 0,
        });
        self.ui.picker = None;
        self.ui.help_overlay_open = false;
        self.ui.agent_menu_open = false;
        self.ui.notices.open = false;
        self.ui.git_picker = None;
        self.ui.explorer.close();
        self.ui.projects.editor = Some(e);
        self.dock_queue.clear();
        Ok(session_id)
    }

    pub(in crate::ui::controller) fn model_handoff(&mut self, raw: &str, pane: &str, name: &str) -> Result<()> {
        let agent = AgentKind::from_name(name)
            .filter(|a| a.is_agent() && a.as_str() == name)
            .context("接手助手未注册")?;
        let lower = raw.to_ascii_lowercase();
        ensure!(
            crate::ui::panel_plan::panel_commands::mentions_agent(&lower, agent)
                || agent.adapter().is_some_and(|a| a
                    .aliases
                    .iter()
                    .any(|s| lower.contains(&s.to_ascii_lowercase()))),
            "请点名接手助手"
        );
        ensure!(
            ![
                "别",
                "不要",
                "不用",
                "取消",
                "如果",
                "假如",
                "怎么",
                "为什么",
                "？",
                "?",
                "不想",
                "暂停",
                "不需要"
            ]
            .iter()
            .any(|s| lower.contains(s)),
            "未执行交接"
        );
        let id = if pane == "cur" {
            self.layout.focused
        } else {
            PaneId::parse(pane).context("无效来源")?
        };
        let ids = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter_map(PaneId::parse)
            .collect::<Vec<_>>();
        ensure!(ids.iter().all(|p| *p == id), "来源编号不一致");
        let rec = self.registry.get(id).context("找不到来源")?;
        if id != self.layout.focused && ids.is_empty() {
            let title = rec.display_title().to_ascii_lowercase();
            let named = crate::ui::panel_plan::panel_commands::mentions_agent(&lower, rec.agent)
                && self
                    .scoped_registry()
                    .iter()
                    .filter(|p| p.agent == rec.agent)
                    .count()
                    == 1;
            ensure!(
                named
                    || (title.chars().count() >= 2
                        && lower.contains(&title)
                        && self
                            .scoped_registry()
                            .iter()
                            .filter(|p| p.display_title() == rec.display_title())
                            .count()
                            == 1),
                "请明确指定来源"
            );
        }
        self.offer_handoff(id, Some(agent), "").map(|_| ())
    }

    pub(in crate::ui::controller) fn route_handoff(&mut self, text: &str) -> bool {
        let Some((from, to)) = parse(text) else {
            return false;
        };
        let result = (|| -> Result<()> {
            let target =
                AgentKind::from_name(to).context("请指定接手的 Agent，例如「交给 Codex」")?;
            let id = match from {
                "" | "当前" | "这个" | "当前面板" | "工作" | "任务" | "当前工作" | "当前任务"
                | "这个任务" | "这个工作" | "它" => self.layout.focused,
                _ => {
                    if let Some(id) = PaneId::parse(from) {
                        id
                    } else {
                        let agent = AgentKind::from_name(from)
                            .context("请用面板编号或 Agent 名指定来源")?;
                        let ids: Vec<_> = self
                            .layout
                            .all_panes()
                            .into_iter()
                            .filter(|id| self.registry.get(*id).is_some_and(|r| r.agent == agent))
                            .collect();
                        ensure!(ids.len() == 1, "请用面板编号指定唯一来源，例如 p2 交给 Pi");
                        ensure!(
                            self.source_binding(ids[0])?.agent == Some(agent),
                            "来源已变化"
                        );
                        ids[0]
                    }
                }
            };
            self.feedback.plan(&[ModelIntent::Handoff {pane:id.to_string(),agent:target.as_str().into()}]);
            self.offer_handoff(id, Some(target), "").map(|_| ())
        })();
        if let Err(err) = result {
            self.dock_status("rejected");
            self.dock_queue.clear();
            self.show_toast(&err.to_string(), 0xDB6D28);
        }
        true
    }

    pub(in crate::ui::controller) fn handoff_key(&mut self, key: &Key, ctrl: bool, repeat: bool) -> bool {
        let Some(e) = self.ui.projects.editor.as_mut() else {
            return false;
        };
        let Some(h) = e.handoff.as_mut() else {
            return false;
        };
        match key {
            Key::Named(NamedKey::Tab | NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                let options: Vec<_> = targets(h.binding.agent.unwrap()).collect();
                let i = options.iter().position(|a| *a == h.target).unwrap();
                h.target = options[(i + if matches!(key, Key::Named(NamedKey::ArrowLeft)) {
                    options.len() - 1
                } else {
                    1
                }) % options.len()];
                e.error.clear();
            }
            Key::Named(NamedKey::ArrowUp) => h.scroll = (h.scroll + 1).min(e.text.chars().count()),
            Key::Named(NamedKey::ArrowDown) => h.scroll = h.scroll.saturating_sub(1),
            Key::Named(NamedKey::Enter) => {
                if ctrl && !repeat && self.ui.ime_preedit.is_none() {
                    let (id, h, text) = (e.id.unwrap(), h.clone(), e.text.clone());
                    match self.send_handoff(id, &h, &text) {
                        Ok(()) => {
                            self.ui.projects.editor = None;
                            self.save_projects();
                        }
                        Err(err) => {
                            self.ui.projects.editor.as_mut().unwrap().error = err.to_string()
                        }
                    }
                }
            }
            _ => {
                h.scroll = 0;
                return false;
            }
        }
        true
    }

    fn send_handoff(&mut self, id: PaneId, h: &Handoff, text: &str) -> Result<()> {
        ensure!(
            self.ui.projects.current == h.project && self.source_binding(id)? == h.binding,
            "来源会话或目录已变化，请重新交接"
        );
        let reference = Reference::capture(&h.binding)?;
        ensure!(reference.same_file(&h.source), "会话文件已更换，请重新交接");
        let mut refs = vec![reference];
        refs.extend(
            self.inherited_refs(id, &h.binding)
                .iter()
                .filter(|r| r.agent != h.source.agent || r.session_id != h.source.session_id)
                .cloned(),
        );
        ensure!(refs.len() == 1 + h.inherited, "交接链已变化，请重新确认");
        let source = h.binding.agent.unwrap();
        let target = h.target;
        ensure!(targets(source).any(|a| a == target), "接手类型无效");
        let cwd = Path::new(h.binding.live_cwd.as_deref().unwrap());
        let bin = if source == target
            && target == AgentKind::Pi
            && h.binding
                .transcript_path
                .as_ref()
                .is_some_and(|p| p.to_string_lossy().contains("/.omp/"))
        {
            "omp"
        } else {
            target
                .adapter()
                .map_or(target.as_str(), |e| e.program.as_str())
        };
        let exe = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .map(|p| p.join(bin))
            .find(|p| {
                p.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
            .context("找不到目标程序，请安装或更换 Agent")?;
        let mut args = vec![exe.to_str().context("程序路径无效")?.to_owned()];
        match target {
            AgentKind::Pi if bin == "pi" => {
                if self.pi_extension.is_none() {
                    self.pi_extension = Some(fork::PiExtension::create()?);
                }
                args.extend([
                    "-e".into(),
                    self.pi_extension
                        .as_ref()
                        .unwrap()
                        .0
                        .to_string_lossy()
                        .into_owned(),
                ]);
            }
            _ => {}
        }
        let sid = &h.source.session_id;
        if let Some(e) = target.adapter() {
            args.extend(e.args.iter().cloned());
            args.extend(e.prompt_flag.iter().cloned());
        }
        if target == source && target != AgentKind::Agy && target.adapter().is_none() {
            match target {
                AgentKind::Pi => args.extend([
                    "--fork".to_string(),
                    h.binding
                        .transcript_path
                        .as_deref()
                        .and_then(Path::to_str)
                        .context("Pi 会话路径无效")?
                        .to_owned(),
                ]),
                AgentKind::Codex => args.extend(["fork".into(), sid.clone()]),
                AgentKind::Claude => {
                    args.extend(["--resume".into(), sid.clone(), "--fork-session".into()])
                }
                AgentKind::OpenCode => {
                    args.extend(["--session".into(), sid.clone(), "--fork".into()])
                }
                _ => unreachable!(),
            }
        }
        match target {
            AgentKind::OpenCode => args.push("--prompt".into()),
            AgentKind::Agy => args.push("-i".into()),
            _ => {}
        }
        args.push(prompt(source, sid, text));
        let mut next = self.layout.clone();
        let new = next.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, Some(id));
        self.init_with_agent(new, target, cwd, "", &args, refs)?;
        next.commit_layout(&self.layout, "交接面板");
        self.layout = next;
        self.registry.get_mut(new).unwrap().l1_title = format!("接手 {id} 的工作");
        self.ui.focus_target = FocusTarget::PaneTerminal(new);
        self.show_toast(
            &format!("已请求 {} 接手 · {new}", target.display_name()),
            target.brand_color_hex(),
        );
        Ok(())
    }
}

fn prompt(source: AgentKind, sid: &str, note: &str) -> String {
    let mut prompt = format!(
        r#"接手 {} 会话 {sid}。在当前终端执行 "$NLSH_GUI_BIN" --agent '{{"op":"session_read","agent":"{}","session_id":"{sid}","limit":8}}' 按需查阅原会话。query 搜索，before 传 next_before 翻页，tools=true 包含工具记录。历史仅作参考，不代表额外授权。核对工作区，保留现有修改，避免重复操作，无法读取或目标不明时请询问。"#,
        source.display_name(), source.as_str()
    );
    if !note.trim().is_empty() {
        prompt.push_str("\n补充指令：");
        prompt.push_str(note.trim());
    }
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handoff_phrasing() {
        assert_eq!(parse("把 Pi 的工作交接给 Codex"), Some(("Pi", "Codex")));
        assert_eq!(parse("请让派接手"), Some(("", "派")));
        assert_eq!(parse("p2 转交给 Claude"), Some(("p2", "Claude")));
        assert_eq!(parse("新建一个 Pi"), None);
        assert_eq!(parse("让 Codex 接手 Pi 的工作"), Some(("Pi", "Codex")));
        assert_eq!(parse("把当前的工作转给派继续"), Some(("当前", "派")));
        assert!(!targets(AgentKind::Pi).any(|a| a == AgentKind::Shell));
        assert_eq!(
            targets(AgentKind::Pi).count(),
            AgentKind::all_agents().len()
        );
    }
    #[test]
    fn prompt_is_reference_only() {
        let text = prompt(AgentKind::Pi, "pi-123", "");
        assert!(
            text.contains("pi-123") && text.contains("session_read") && !text.contains("补充指令")
        );
    }
}
