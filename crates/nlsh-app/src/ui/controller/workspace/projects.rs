//! Project switches exchange layout trees. PTYs and telemetry keep their ids.
use crate::ui::controller::*;
use anyhow::{bail, ensure};
use std::collections::BTreeMap;

pub(in crate::ui::controller) const DESK: &str = "桌面";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(in crate::ui::controller) struct Saved {
    layout: LayoutTree,
    #[serde(default)]
    titles: BTreeMap<PaneId, String>,
    dirs: BTreeMap<PaneId, PathBuf>,
}

#[derive(Default)]
pub(in crate::ui::controller) struct Projects {
    live: BTreeMap<String, LayoutTree>,
    /// Canonical SSH destination (host/session) -> user-selected display name.
    pub(in crate::ui::controller) remote:BTreeMap<String,String>,
    pub(in crate::ui::controller) cold: BTreeMap<String, Saved>,
}

pub(in crate::ui::controller) fn name(raw: &str) -> Result<String> {
    let n = raw.trim().trim_matches(['「', '」', '“', '”', '"', ' ']);
    ensure!(
        !n.is_empty()
            && n.chars().count() <= 24
            && n.chars().all(|c| c.is_alphanumeric() || " -_.".contains(c))
            && !n.contains("工程")
            && !n.contains("项目")
            && !matches!(n, "当前" | "这个" | "现在" | "所有" | "全部"),
        "请使用 1 到 24 字的工程名"
    );
    Ok(n.into())
}

#[derive(Debug, PartialEq)]
pub(in crate::ui::controller) enum Request {
    List,
    New(String),
    Save(String),
    Move(Vec<PaneId>, String),
    Open(String, String),
    Park,
    Here(String),
}
#[cfg(test)]
pub(crate) fn valid_scoped_input(raw: &str, name: &str, cmd: &str, focus: PaneId) -> bool {
    matches!(parse(raw,focus),Ok(Some(Request::Open(n,c))) if n==name && c==cmd)
}
fn parse(raw: &str, focus: PaneId) -> Result<Option<Request>> {
    let text = raw
        .trim()
        .trim_end_matches(['。', '！', '!'])
        .trim_start_matches("请")
        .trim_start_matches("帮我")
        .trim_start_matches("先")
        .trim()
        .replace("项目", "工程");
    let t = text.as_str();
    if !t.contains("工程") && !matches!(t, "回到桌面" | "返回桌面") {
        return Ok(None);
    }
    if [
        "不要",
        "不用",
        "别",
        "怎么",
        "如何",
        "撤回",
        "为什么",
        "取消",
        "假如",
        "如果",
        "没让",
        "否认",
        "没要求",
        "没说",
        "没有要求",
        "不是要",
        "并没有",
    ]
    .iter()
    .any(|w| t.contains(w))
    {
        bail!("未执行工程操作")
    }
    if matches!(
        t,
        "工程"
            | "工程列表"
            | "打开工程"
            | "打开工程列表"
            | "看看工程"
            | "有哪些工程"
            | "显示工程"
            | "切换工程"
            | "查看工程"
    ) {
        return Ok(Some(Request::List));
    }
    if matches!(
        t,
        "收起工程"
            | "收回工程"
            | "收起当前工程"
            | "收起这个工程"
            | "隐藏当前工程"
            | "收回当前工程"
            | "回到桌面"
            | "返回桌面"
    ) {
        return Ok(Some(Request::Park));
    }
    for prefix in ["新建工程", "创建工程", "新开工程", "新建一个工程"] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return Ok(Some(Request::New(name(rest.trim_start_matches("叫"))?)));
        }
    }
    for prefix in [
        "保存为工程",
        "保存工程",
        "把当前面板保存为工程",
        "把这些面板保存为工程",
        "把所有面板保存为工程",
        "将当前面板组保存为工程",
        "把当前布局保存为工程",
        "把当前窗口保存为工程",
    ] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return Ok(Some(Request::Save(name(rest)?)));
        }
    }
    for verb in [
        "放到",
        "放进",
        "加入",
        "移入",
        "移到",
        "归入",
        "放入",
        "打包成",
        "保存为",
    ] {
        if let Some((left, right)) = t.split_once(verb) {
            let Some(n) = right
                .trim()
                .strip_prefix("工程")
                .or_else(|| right.trim_end_matches('里').strip_suffix("工程"))
            else {
                continue;
            };
            let n = name(n)?;
            let source = left.trim_start_matches(['把', '将']).trim();
            if matches!(source, "全部面板" | "所有面板" | "这些面板" | "当前布局") {
                return Ok(Some(Request::Save(n)));
            }
            let ids = if matches!(source, "这个面板" | "当前面板" | "当前盘" | "这个盘" | "它")
            {
                vec![focus]
            } else {
                source
                    .split(['和', '与', '、', ',', '，', ' '])
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        PaneId::parse(&s.to_ascii_lowercase())
                            .ok_or_else(|| anyhow::anyhow!("请指定当前工程的面板编号，如 p1 和 p2"))
                    })
                    .collect::<Result<Vec<_>>>()?
            };
            ensure!(!ids.is_empty(), "请指定要移动的面板");
            return Ok(Some(Request::Move(ids, n)));
        }
    }
    if let Some((n, cmd)) = t
        .split_once("工程打开后")
        .or_else(|| t.split_once("工程切过去后"))
    {
        return Ok(Some(Request::Open(
            name(n)?,
            cmd.trim_start_matches(['，', ',', ' '])
                .trim_start_matches("然后")
                .trim_start_matches('再')
                .to_owned(),
        )));
    }
    let tail = |s: &str| {
        s.trim_start_matches(['里', '内', '中', '后', '，', ',', ' ', '。'])
            .trim_start_matches("接着")
            .trim_start_matches("然后")
            .trim_start_matches('再')
            .trim()
            .to_owned()
    };
    for prefix in [
        "在",
        "到",
        "去",
        "打开",
        "切换到",
        "切到",
        "进入",
        "调出",
        "唤出",
        "召唤",
        "回到",
        "恢复",
        "展开",
        "显示",
    ] {
        if let Some(rest) = t.strip_prefix(prefix) {
            let (n, cmd) = if let Some(rest) = rest.trim().strip_prefix("工程") {
                rest.split_once(['，', ',']).unwrap_or((rest, ""))
            } else if let Some(pair) = rest.split_once("工程") {
                pair
            } else {
                continue;
            };
            let cmd = tail(cmd);
            if matches!(n.trim(), "当前" | "这个" | "本") {
                return Ok(Some(Request::Here(cmd)));
            }
            return Ok(Some(Request::Open(name(n)?, cmd)));
        }
    }
    if let Some((n, cmd)) = t.split_once("工程里").or_else(|| t.split_once("工程内")) {
        if matches!(n, "当前" | "本" | "这个") {
            return Ok(Some(Request::Here(tail(cmd))));
        }
        return Ok(Some(Request::Open(name(n)?, tail(cmd))));
    }
    if let Some((n, cmd)) = t.split_once("工程") {
        if !n.is_empty() && !cmd.is_empty() {
            let cmd = cmd
                .trim_start_matches("切过去后")
                .trim_start_matches("打开一下")
                .trim_start_matches("打开");
            return Ok(Some(Request::Open(name(n)?, tail(cmd))));
        }
    }
    if raw.contains("工程") {
        bail!("请指定工程名称，如「打开前端工程」")
    }
    Ok(None)
}

fn scoped(reg: &PaneRegistry, tree: &LayoutTree) -> PaneRegistry {
    let mut visible = PaneRegistry::new();
    for id in tree.all_panes() {
        if let Some(rec) = reg.get(id) {
            visible.insert(rec.clone())
        }
    }
    visible
}
impl CockpitApp {
    pub(in crate::ui::controller) fn scoped_registry(&self) -> PaneRegistry {
        scoped(&self.registry, &self.layout)
    }
    pub(in crate::ui::controller) fn project_snapshot(&self) -> BTreeMap<String, Saved> {
        let mut stored = self.projects.cold.clone();
        stored.remove(DESK);
        for (n, tree) in self
            .projects
            .live
            .iter()
            .chain(std::iter::once((&self.ui.projects.current, &self.layout)))
        {
            if n == DESK {
                continue;
            }
            let dirs = tree
                .all_panes()
                .into_iter()
                .filter_map(|id| {
                    self.registry
                        .get(id)
                        .map(|rec| (id, PathBuf::from(&rec.cwd)))
                })
                .collect();
            stored.insert(
                n.clone(),
                Saved {
                    layout: tree.clone(),
                    titles: tree
                        .all_panes()
                        .into_iter()
                        .filter_map(|id| {
                            self.registry.get(id)?.manual_title.clone().map(|t| (id, t))
                        })
                        .collect(),
                    dirs,
                },
            );
        }
        stored
    }
    fn materialize(&mut self, n: &str) -> Result<()> {
        let Some(saved) = self.projects.cold.get(n).cloned() else {
            return Ok(());
        };
        let (tree, map) = saved.layout.restored(&mut self.layout)?;
        let mut started = vec![];
        for (old, new) in map {
            let dir = saved
                .dirs
                .get(&old)
                .filter(|p| p.is_dir())
                .unwrap_or(&self.cwd)
                .clone();
            if let Err(e) = self.init_pane_runtime(new, AgentKind::Shell, &dir, "") {
                for id in started {
                    self.close_pane_runtime(id)
                }
                return Err(e);
            }
            self.registry.get_mut(new).unwrap().manual_title = saved.titles.get(&old).cloned();
            started.push(new);
        }
        self.projects.cold.remove(n);
        self.projects.live.insert(n.to_string(), tree);
        Ok(())
    }
    fn blank(&mut self) -> Result<LayoutTree> {
        let dir = self
            .registry
            .get(self.layout.focused)
            .map(|r| PathBuf::from(&r.cwd))
            .filter(|p| p.is_dir())
            .unwrap_or(self.cwd.clone());
        let id = self.layout.alloc_id();
        self.init_pane_runtime(id, AgentKind::Shell, &dir, "")?;
        LayoutTree::group(&[id])
    }
    pub(in crate::ui::controller) fn switch_to(&mut self, n: &str) -> Result<()> {
        if self.ui.projects.current == n {
            return Ok(());
        }
        ensure!(
            self.ui.inline_banner.is_none() && !self.ui.git_busy,
            "请先完成当前确认或 Git 操作"
        );
        self.materialize(n)?;
        let mut next = self
            .projects
            .live
            .remove(n)
            .ok_or_else(|| anyhow::anyhow!("找不到工程「{n}」"))?;
        next.reserve_from(&self.layout);
        let old = std::mem::replace(&mut self.ui.projects.current, n.into());
        self.projects
            .live
            .insert(old, std::mem::replace(&mut self.layout, next));
        self.reset_view();
        Ok(())
    }
    fn reset_view(&mut self) {
        self.ui.runs.reset();
        self.ui.focus_target = FocusTarget::PaneTerminal(self.layout.focused);
        self.ui.selection = None;
        self.ui.projects.selected = None;
        self.ui.picker = None;
        self.ui.git_picker = None;
        self.ui.explorer.close();
        self.ui.notices.open = false;
        self.ui.agent_menu_open = false;
        self.ui.help_overlay_open = false;
        self.ui.ime_preedit = None;
        self.ui.dragging_divider = false;
        self.reorder = None;
        self.drag = None;
        self.selecting_pane = None;
        self.hits.clear();
        self.pane_body_rects.clear();
        self.last_sidebar_cwd.clear();
        self.ui.shell_sidebar = ShellSidebarData::default();
        self.ui.sidebar_scroll = 0;
        self.ui.motion.panes.clear();
        if self.ui.inferring {
            self.discard_inference = true;
            self.dock_queue.clear()
        }
    }
    /// Shared cleanup after PTY exit or an authorized manual close.
    pub(in crate::ui::controller) fn retire_pane(&mut self, id: PaneId) -> Result<()> {
        let parked = self.project_for(id);
        let tree = match &parked {
            Some(name) => self.projects.live.get_mut(name).unwrap(),
            None => &mut self.layout,
        };
        ensure!(tree.contains(id), "找不到退出面板所属的工程");
        if tree.pane_count() > 1 {
            tree.apply_ui(id, UiOp::Close, None, None, None, None)?;
            if parked.is_none() {
                self.drag = None;
                self.reorder = None;
                self.ui.dragging_divider = false;
                self.hits.clear();
                self.pane_body_rects.clear();
                if matches!(self.ui.focus_target, FocusTarget::PaneTerminal(p) if p == id) {
                    self.ui.ime_preedit = None;
                }
            }
        } else {
            // Keep a cold project entry, without leaving an exited PTY in a live tree.
            let (name, mut layout) = if let Some(name) = parked {
                let tree = self.projects.live.remove(&name).unwrap();
                (name, tree)
            } else {
                let next = self.projects.live.keys()
                    .min_by_key(|name| name.as_str() != DESK)
                    .cloned().ok_or_else(|| anyhow::anyhow!("没有其他运行中的工程"))?;
                let mut tree = self.projects.live.remove(&next).unwrap();
                tree.reserve_from(&self.layout);
                let old = std::mem::replace(&mut self.ui.projects.current, next);
                let layout = std::mem::replace(&mut self.layout, tree);
                self.reset_view();
                (old, layout)
            };
            layout.zoomed = None;
            let mut saved = Saved { layout, dirs: BTreeMap::new(), titles: BTreeMap::new() };
            if let Some(rec) = self.registry.get(id) {
                saved.dirs.insert(id, PathBuf::from(&rec.cwd));
                if let Some(title) = &rec.manual_title {
                    saved.titles.insert(id, title.clone());
                }
            }
            self.projects.cold.insert(name, saved);
        }
        self.close_pane_runtime(id);
        Ok(())
    }

    pub(in crate::ui::controller) fn project_for(&self, id: PaneId) -> Option<String> {
        self.projects
            .live
            .iter()
            .find(|(_, t)| t.contains(id))
            .map(|(n, _)| n.clone())
    }

    pub(in crate::ui::controller) fn board_pane_memberships(
        &self,
    ) -> Vec<(PaneId, String, bool, bool)> {
        let mut out = Vec::with_capacity(self.panes.len());
        let cur = self.ui.projects.current.clone();
        for id in self.layout.all_panes() {
            out.push((id, cur.clone(), true, self.layout.hidden.contains(&id)));
        }
        for (name, tree) in &self.projects.live {
            for id in tree.all_panes() {
                out.push((id, name.clone(), false, tree.hidden.contains(&id)));
            }
        }
        out
    }
    pub(in crate::ui::controller) fn project_request(&mut self, request: Request) -> Result<()> {
        ensure!(
            self.ui.inline_banner.is_none() && !self.ui.git_busy,
            "请先完成当前确认或 Git 操作"
        );
        let exists = |n: &str| {
            n == DESK
                || n == self.ui.projects.current
                || self.projects.live.contains_key(n)
                || self.projects.cold.contains_key(n)
        };
        match request {
            Request::List => {
                self.project_menu();
                return Ok(());
            }
            Request::Park => self.switch_to(DESK)?,
            Request::Here(cmd) => {
                ensure!(
                    !cmd.is_empty() && !cmd.contains("工程"),
                    "请指定当前工程的操作"
                );
                self.dispatch_dock_input(cmd, InputMode::ForceNl);
                return Ok(());
            }
            Request::Open(n, cmd) => {
                let cold = self.projects.cold.contains_key(&n);
                ensure!(exists(&n), "找不到工程「{n}」");
                if cmd.is_empty() {
                    self.switch_to(&n)?;
                    if cold {
                        self.show_toast("已恢复布局与目录，终端为新会话", 0x58A6FF);
                        return Ok(());
                    }
                } else {
                    ensure!(!cmd.contains("工程"), "一次只能指定一个工程");
                    if self.model_enabled() || referent::recognized(&cmd) {
                        self.switch_to(&n)?;
                        self.dispatch_dock_input(cmd, InputMode::ForceNl);
                        return Ok(());
                    }
                    self.materialize(&n)?;
                    let tree = self.projects.live.get(&n).unwrap_or(&self.layout);
                    // A resolved but invalid request must not change workspaces.
                    // Only unresolved wording can fall through to scoped inference.
                    let steps =
                        crate::ui::panel_plan::local(&cmd, tree, &scoped(&self.registry, tree))
                            .map_err(anyhow::Error::msg)?;
                    if let Some(steps) = steps {
                        crate::ui::panel_plan::Plan::check(tree, steps.clone(), &cmd)
                            .map_err(anyhow::Error::msg)?;
                        self.switch_to(&n)?;
                        self.execute_intent_queue(steps, &cmd, self.layout.focused);
                    } else {
                        self.switch_to(&n)?;
                        self.dispatch_dock_input(cmd, InputMode::ForceNl);
                    }
                    return Ok(());
                }
            }
            Request::New(n) => {
                ensure!(!exists(&n), "已有同名工程，使用打开工程");
                let tree = self.blank()?;
                self.projects.live.insert(n.clone(), tree);
                self.switch_to(&n)?;
            }
            Request::Save(n) => {
                ensure!(!exists(&n), "已有同名工程，使用移入面板");
                let empty = self.blank()?;
                let old = std::mem::replace(&mut self.ui.projects.current, n);
                self.projects.live.insert(old, empty);
                self.reset_view();
            }
            Request::Move(ids, n) => {
                ensure!(self.ui.projects.current != n, "已在该工程");
                ensure!(
                    ids.iter().all(|p| self.layout.contains(*p))
                        && ids.iter().collect::<HashSet<_>>().len() == ids.len(),
                    "面板重复或不在当前工程"
                );
                self.materialize(&n)?;
                let mut dest = self.projects.live.get(&n).cloned();
                ensure!(
                    dest.as_ref().map_or(0, LayoutTree::pane_count) + ids.len() <= 32,
                    "工程最多容纳 32 个面板"
                );
                let all = ids.len() == self.layout.pane_count();
                let mut from = self.layout.clone();
                if !all {
                    for id in &ids {
                        from.apply_ui(*id, UiOp::Close, None, None, None, None)?;
                    }
                }
                let mut target = if let Some(ref mut t) = dest {
                    t.append_group(&ids);
                    dest.unwrap()
                } else if all {
                    self.layout.clone()
                } else {
                    LayoutTree::group(&ids)?
                };
                if all {
                    from = self.blank()?
                }
                target.reserve_from(&from);
                self.layout = from;
                self.projects.live.insert(n.clone(), target);
                self.reset_view();
                self.show_toast(&format!("已将 {} 个面板移入「{n}」", ids.len()), 0x58A6FF);
                return Ok(());
            }
        }
        self.show_toast(
            &format!(
                "{}  ·  {} 个面板",
                self.ui.projects.current,
                self.layout.pane_count()
            ),
            0x58A6FF,
        );
        Ok(())
    }
    pub(in crate::ui::controller) fn route_project(&mut self, text: &str) -> bool {
        match parse(text, self.layout.focused) {
            Ok(None) => false,
            result => {
                self.feedback.route("project");
                if let Err(e) = result.and_then(|r| match r {
                    Some(request) => self.project_request(request),
                    None => Ok(()),
                }) {
                    self.dock_queue.clear();
                    self.dock_status("failed");
                    self.show_toast(&e.to_string(), 0xDB6D28)
                }
                true
            }
        }
    }
}
impl CockpitApp {
    pub(in crate::ui::controller) fn project_list(&self) -> Vec<(String, usize, bool)> {
        let mut entries = vec![(
            self.ui.projects.current.clone(),
            self.layout.pane_count(),
            false,
        )];
        entries.extend(
            self.projects
                .live
                .iter()
                .map(|(n, l)| (n.clone(), l.pane_count(), false)),
        );
        entries.extend(
            self.projects
                .cold
                .iter()
                .map(|(n, s)| (n.clone(), s.layout.pane_count(), true)),
        );
        entries.sort_by_key(|r| (r.0 != DESK, r.0.clone()));
        entries
    }
    pub(in crate::ui::controller) fn project_menu(&mut self) {
        if self.ui.projects.selected.take().is_some() {
            return;
        }
        self.ui.picker = None;
        self.ui.explorer.close();
        self.ui.notices.open = false;
        self.ui.git_picker = None;
        self.ui.agent_menu_open = false;
        self.ui.help_overlay_open = false;
        self.ui.projects.entries = self.project_list();
        self.ui.projects.destinations.clear();
        for (dest,alias) in &self.projects.remote {
            let link=self.parked.iter().find(|r|r.destination()==*dest && r.ready);
            let m=&mut self.ui.projects;
            m.destinations.insert(m.entries.len(),dest.clone());
            let label=if alias.is_empty(){dest.clone()}else{format!("{alias} · {dest}")};
            m.entries.push((label,link.map_or(0,|r|r.panels.len()),link.is_none()));
        }
        let m = &mut self.ui.projects;
        m.selected = m.entries.iter().position(|r| r.0 == m.current);
    }
    pub(in crate::ui::controller) fn edit_project(&mut self, action: usize) {
        use crate::ui::project_ui::{Editor,ProjectAction};
        let mut editor=Editor::new(None,String::new());
        editor.action=Some(match action{
            0=>ProjectAction::New,
            1=>ProjectAction::Save,
            _=>ProjectAction::Move(self.layout.focused),
        });
        self.ui.projects.editor=Some(editor);
    }
    pub(in crate::ui::controller) fn choose_project(&mut self, i: usize) {
        self.resume_after_menu=None;
        self.ui.projects.selected = None;
        if let Some(dest)=self.ui.projects.destinations.get(&i).cloned(){
            self.connect_host(dest,false);
            return;
        }
        if let Some((n, _, _)) = self.ui.projects.entries.get(i).cloned() {
            if let Err(e) = self.project_request(Request::Open(n, String::new())) {
                self.show_toast(&e.to_string(), 0xDB6D28)
            }
        }
    }
    pub(in crate::ui::controller) fn edit_pane(&mut self, id: PaneId) {
        if let Some(rec) = self.scoped_registry().get(id) {
            self.ui.projects.editor = Some(crate::ui::project_ui::Editor::new(
                Some(id),
                rec.display_title().to_owned(),
            ));
        }
    }
    pub(in crate::ui::controller) fn editor_key(&mut self, key: &Key, ctrl: bool, repeat: bool) {
        if self.handoff_key(key, ctrl, repeat) { return; }
        let Some(e) = self.ui.projects.editor.as_mut() else {
            return;
        };
        match key {
            Key::Named(NamedKey::Escape) => self.ui.projects.editor = None,
            Key::Named(NamedKey::Enter) if !repeat => {
                let e = e.clone();
                use crate::ui::project_ui::ProjectAction;
                let result=if let Some(action)=e.action {
                    name(&e.text).and_then(|n|self.project_request(match action{
                        ProjectAction::New=>Request::New(n),
                        ProjectAction::Save=>Request::Save(n),
                        ProjectAction::Move(id)=>Request::Move(vec![id],n),
                    }))
                }else{self.commit_name(e.id,&e.original,&e.text)};
                if let Err(err) = result {
                    self.ui.projects.editor.as_mut().unwrap().error = err.to_string();
                    return;
                }
                if e.action.is_some(){self.ui.projects.selected=None;self.resume_after_menu=None;}
                self.ui.projects.editor = None;
                self.save_projects();
            }
            Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
                if e.replace {
                    e.text.clear()
                } else {
                    e.text.pop();
                }
                e.replace = false;
            }
            Key::Named(NamedKey::Space) => e.input(" "),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("a") => e.replace = true,
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("v") => {
                if let Some(s) = clipboard_paste() {
                    e.input(&s)
                }
            }
            Key::Character(c) if !ctrl => e.input(c),
            _ => {}
        }
    }
    pub(in crate::ui::controller) fn commit_name(&mut self, id: Option<PaneId>, old: &str, new: &str) -> Result<()> {
        let new = new.trim();
        if let Some(id) = id {
            ensure!(self.layout.all_panes().contains(&id), "面板已移出当前工程");
            ensure!(new.chars().count() <= 48, "标题最多 48 字");
            let rec = self
                .registry
                .get_mut(id)
                .ok_or_else(|| anyhow::anyhow!("面板已关闭"))?;
            rec.manual_title = (!new.is_empty()).then(|| new.to_owned());
            return Ok(());
        }
        let new = name(new)?;
        if let Some(alias)=self.projects.remote.get_mut(old) {
            *alias=new;
            self.ui.projects.selected=None;
            self.project_menu();
            self.ui.projects.selected=self.ui.projects.destinations.iter().find_map(|(&i,d)|(d==old).then_some(i));
            return Ok(());
        }
        ensure!(old != DESK && new != DESK, "桌面为保留名称");
        if new == old {
            return Ok(());
        }
        ensure!(
            new != self.ui.projects.current
                && !self.projects.live.contains_key(&new)
                && !self.projects.cold.contains_key(&new),
            "已有同名工程"
        );
        if old == self.ui.projects.current {
            self.ui.projects.current = new.clone();
        } else if let Some(tree) = self.projects.live.remove(old) {
            self.projects.live.insert(new.clone(), tree);
        } else if let Some(saved) = self.projects.cold.remove(old) {
            self.projects.cold.insert(new.clone(), saved);
        } else {
            bail!("工程已不存在")
        }
        self.ui.runs.rename_project(old,&new);
        self.ui.projects.selected = None;
        self.project_menu();
        self.ui.projects.selected = self.ui.projects.entries.iter().position(|e| e.0 == new);
        Ok(())
    }
    pub(in crate::ui::controller) fn project_key(&mut self, key: &Key, alt: bool, shift: bool, repeat: bool) -> bool {
        if alt && matches!(key,Key::Character(c) if c.eq_ignore_ascii_case("w")) {
            if !repeat {
                if shift {
                    self.route_project("收起工程");
                } else {
                    self.project_menu();
                }
            }
            return true;
        }
        let Some(i) = self.ui.projects.selected else {
            return false;
        };
        let n = self.ui.projects.entries.len();
        match key {
            Key::Named(NamedKey::Escape) => self.ui.projects.selected = None,
            Key::Named(NamedKey::Enter) if !repeat => self.choose_project(i),
            Key::Named(NamedKey::ArrowDown) => self.ui.projects.selected = Some((i + 1) % n),
            Key::Named(NamedKey::ArrowUp) => self.ui.projects.selected = Some((i + n - 1) % n),
            Key::Character(c) if c.eq_ignore_ascii_case("j") => {
                self.ui.projects.selected = Some((i + 1) % n)
            }
            Key::Character(c) if c.eq_ignore_ascii_case("k") => {
                self.ui.projects.selected = Some((i + n - 1) % n)
            }
            Key::Character(c) if !repeat => match c.to_ascii_lowercase().as_str() {
                "o" => {
                    self.ui.projects.selected=None;
                    self.choose_host();
                }
                "d" if self.ui.projects.destinations.contains_key(&i) => {
                    let dest=&self.ui.projects.destinations[&i];
                    self.projects.remote.remove(dest);
                    self.parked.retain(|r|r.destination()!=*dest);
                    self.ui.projects.selected=None;
                    self.project_menu();
                    self.checkpoint_view();
                    self.show_toast("已移除 SSH 链接，远端会话仍保留",0x58A6FF);
                }
                "r" => {
                    if let Some(dest)=self.ui.projects.destinations.get(&i){
                        let mut editor=crate::ui::project_ui::Editor::new(None,dest.clone());
                        editor.text=self.projects.remote.get(dest).cloned().unwrap_or_default();
                        self.ui.projects.editor=Some(editor);
                        return true;
                    }
                    let old = self.ui.projects.entries[i].0.clone();
                    if old == DESK {
                        self.show_toast("桌面是固定工作区", 0xDB6D28);
                    } else {
                        self.ui.projects.editor =
                            Some(crate::ui::project_ui::Editor::new(None, old));
                    }
                }
                "n"|"s"|"m" if self.ui.projects.destinations.contains_key(&i)=>{}
                "n" => self.edit_project(0),
                "s" => self.edit_project(1),
                "m" => self.edit_project(2),
                _ => {}
            },
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_scope() {
        let parse = |s| parse(s, PaneId(7)).unwrap();
        assert_eq!(parse("放大当前面板"), None);
        assert_eq!(
            parse("把这个面板移入工程 前端"),
            Some(Request::Move(vec![PaneId(7)], "前端".into()))
        );
        assert_eq!(
            parse("把p1和p2放到后端工程"),
            Some(Request::Move(vec![PaneId(1), PaneId(2)], "后端".into()))
        );
        for text in [
            "在前端工程里放大派",
            "先打开前端工程，然后放大派",
            "切到前端工程后，再放大派",
            "前端工程里放大派",
            "前端工程打开后，放大派",
        ] {
            assert_eq!(
                parse(text),
                Some(Request::Open("前端".into(), "放大派".into())),
                "{text}"
            );
        }
        assert_eq!(
            parse("当前工程里最大化"),
            Some(Request::Here("最大化".into()))
        );
    }
    #[test]
    fn restore_uses_new_ids() {
        let mut desk = LayoutTree::new();
        let mut old = LayoutTree::group(&[PaneId(1), PaneId(2), PaneId(3)]).unwrap();
        old.apply_ui(PaneId(2), UiOp::Hide, None, None, None, None)
            .unwrap();
        old.apply_ui(PaneId(3), UiOp::Zoom, None, None, None, None)
            .unwrap();
        let raw = serde_json::to_vec(&old).unwrap();
        let tree: LayoutTree = serde_json::from_slice(&raw).unwrap();
        let (l, map) = tree.restored(&mut desk).unwrap();
        assert_eq!(l.zoomed, Some(map[&PaneId(3)]));
        assert_eq!(l.hidden, vec![map[&PaneId(2)]]);
        assert!(!l.contains(desk.focused));
        assert!(!l.contains(desk.alloc_id()));
    }
}
