//! Structured session commands. No terminal input, command strings or approval bypass.
use crate::ui::panel_plan::{self, Plan};
use crate::ui::controller::*;
use anyhow::{bail, ensure, Context};
use serde_json::{json, Value};
use std::hash::{Hash, Hasher};

#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    State {},
    Capabilities {},
    Preview {
        steps: Vec<Value>,
    },
    Apply {
        revision: String,
        steps: Vec<Value>,
    },
    Switch {
        revision: String,
        project: String,
    },
    Create {
        revision: String,
        project: String,
    },
    Save {
        revision: String,
        project: String,
    },
    Move {
        revision: String,
        project: String,
        panes: Vec<String>,
    },
    Rename {
        revision: String,
        pane: String,
        title: String,
    },
    Handoff {
        revision: String,
        pane: String,
        agent: AgentKind,
        #[serde(default)]
        note: String,
    },
    Fork {
        revision: String,
        pane: String,
    },
}
fn pane(layout: &LayoutTree, name: &str) -> Result<PaneId> {
    if name == "cur" {
        return Ok(layout.focused);
    }
    PaneId::parse(name)
        .filter(|id| layout.contains(*id))
        .context("面板不在当前工程")
}
fn prepare(
    layout: &LayoutTree,
    registry: &nlsh_layout::PaneRegistry,
    raw: Vec<Value>,
) -> Result<(Plan, LayoutTree)> {
    ensure!((1..=8).contains(&raw.len()), "每次允许 1 至 8 个步骤");
    let mut steps = VecDeque::new();
    let mut tree = layout.clone();
    for mut v in raw {
        if v["act"] == "UI" && v.get("pane").is_none() {
            v["pane"] = json!("cur");
        }
        let step: ModelIntent = serde_json::from_value(v.clone())?;
        ensure!(
            serde_json::to_value(&step)? == v,
            "存在多余字段或非规范参数"
        );
        let step = if matches!(
            step,
            ModelIntent::Ensure { .. } | ModelIntent::Select { .. }
        ) {
            ensure!(steps.is_empty(), "按状态选择或复用助手必须放在第一步");
            panel_plan::semantic::bind(step, &tree, registry).map_err(anyhow::Error::msg)?
        } else {
            step
        };
        match &step {
            ModelIntent::Ui {
                op: UiOp::Close, ..
            }
            | ModelIntent::Spawn {
                layout: SpawnLayout::Current,
                ..
            } => bail!("关闭和原地替换需在界面中操作并确认"),
            ModelIntent::Ui {
                op,
                target,
                dir,
                step,
                region,
                ..
            } => {
                ensure!(
                    target.is_none() || matches!(op, UiOp::Swap | UiOp::Stack),
                    "不适用 target"
                );
                ensure!(
                    dir.is_none() || matches!(op, UiOp::Resize | UiOp::Split),
                    "不适用 dir"
                );
                ensure!(step.is_none() || *op == UiOp::Resize, "不适用 step");
                ensure!(
                    region.is_none() || matches!(op, UiOp::Float | UiOp::Dock | UiOp::Stack),
                    "不适用 region"
                );
                ensure!(
                    target.is_none() || region.is_none(),
                    "不能同时指定 target 和 region"
                );
            }
            ModelIntent::Spawn {
                cwd: None,
                mode: None,
                task: None,
                target,
                region,
                layout,
                dir,
                ..
            } => {
                ensure!(
                    target.is_none() || region.is_none(),
                    "不能同时指定 target 和 region"
                );
                ensure!(
                    dir.is_none() || *layout == SpawnLayout::Split,
                    "标签页不支持 dir"
                );
            }
            _ => bail!("仅允许 UI 操作和新开预设面板"),
        }
        panel_plan::simulate(&mut tree, &step).map_err(anyhow::Error::msg)?;
        steps.push_back(step);
    }
    Ok((
        Plan {
            phase: panel_plan::Phase::Ready,
            pending: steps,
        },
        tree,
    ))
}
impl CockpitApp {
    fn snapshot_for_agent(&self) -> Value {
        let snapshot = self.layout.snapshot();
        let panes:Vec<_>=self.layout.all_panes().into_iter().filter_map(|id|{
            let rec=self.registry.get(id)?;
            let rect=snapshot.visible_panes.iter().find(|(p,_)|*p==id).map(|(_,r)|[r.x,r.y,r.w,r.h]);
            let stack = snapshot.stack_bars.iter().find_map(|s| {
                let index = s.panes.iter().position(|p| *p == id)?;
                Some(json!({"index":index,"count":s.panes.len(),"active":s.panes[s.active_idx].to_string()}))
            });
            Some(json!({"stack":stack,"floating":self.layout.floating.active(id),"id":id.to_string(),"agent":rec.agent.as_str(),"activity":rec.activity.label(),"title":rec.display_title().chars().take(120).collect::<String>(),"manual_title":rec.manual_title.is_some(),"hidden":self.layout.hidden.contains(&id)||(self.layout.floating.concealed && self.layout.floating.active(id)),"rect":rect}))
        }).collect();
        let projects: Vec<_> = self
            .project_list()
            .into_iter()
            .map(|(name, count, cold)| json!({"name":name,"panes":count,"saved_only":cold}))
            .collect();
        let mut state = json!({"session":self.session_name,"project":self.ui.projects.current,"projects":projects,
            "focused":self.layout.focused.to_string(),"zoomed":self.layout.zoomed.map(|p|p.to_string()),"panes":panes,
            "sidebar":self.ui.sidebar_expanded,"notifications_muted":self.ui.notices.muted,"unread":self.ui.notices.count(),
            "busy":self.agent_busy(),"window":self.window.is_some(),"model_loading":self.ui.model_loading,"model_failed":self.model_failed,"model_enabled":self.model_enabled(),
            "view":{"shortcut_lock":self.ui.locked_panes.contains(&self.layout.focused),"launcher":self.ui.agent_menu_open,"handoff":self.ui.projects.editor.as_ref().is_some_and(|e| e.handoff.is_some()),"notices":self.ui.notices.open,"files":self.ui.explorer.active,"git":self.ui.git_picker.is_some(),"picker":self.ui.picker.is_some()}});
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        std::process::id().hash(&mut hash);
        serde_json::to_vec(&self.layout)
            .unwrap_or_default()
            .hash(&mut hash);
        state.to_string().hash(&mut hash);
        state["revision"] = json!(format!("{:016x}", hash.finish()));
        state
    }
    fn agent_busy(&self) -> bool {
        self.remote.is_some() || self.ui.inferring
            || self.ui.inline_banner.is_some()
            || !self.dock_queue.is_empty()
            || self.ui.git_busy
            || self.ui.agent_menu_open
            || self.ui.settings.is_some()
            || self.ui.palette.is_some()
            || self.ui.run_focused()
            || self.ui.projects.editor.is_some()
            || self.ui.projects.selected.is_some()
            || self.reorder.is_some()
            || self.float_drag.is_some()
            || self.drag.is_some()
            || self.ui.ime_preedit.is_some()
            || !self.ui.dock_text.is_empty()
    }
    fn agent_action(&mut self, req: Request) -> Result<Value> {
        use projects::Request as Project;
        match req {
            Request::State {} => Ok(Value::Null),
            Request::Capabilities {} => Ok(json!({
                "version":1, "scope":"current_project", "max_steps":8,
                "read":{"session_read":["agent?","session_id?","limit?","query?","before?","tools?"],"state":[],"capabilities":[],"preview":["steps"]},
                "write_requires_revision":{"apply":["steps"],"switch":["project"],"create":["project"],"save":["project"],"move":["project","panes"],"rename":["pane","title"],"fork":["pane"],"handoff":["pane","agent"]},
                "handoff":{"agents":AgentKind::all_agents(),"confirmation":"Ctrl+Enter in GUI","note_max_chars":640,"target":"new agent in right split","history":"reference_only","optional":["note"]},
                "UI":{"pane":"cur or pane id","ops":["focus","zoom","unzoom","float","tile","hide","show","rows","columns","grid","main_stack","spiral","sidebar_on","sidebar_off","files","git","notices","mute","unmute","read_all","picker"],
                "optional":{"float":"region"},"with_args":{"split":"dir","resize":"dir,step","dock":"region","stack":"target or region","swap":"target"}},
                "ENSURE":{"agent":AgentKind::all_agents(),"first_step_only":true},
                "SELECT":{"state":["confirm","error","thinking","question","idle","tool"],"op":["focus","zoom","show"],"optional":["agent"],"first_step_only":true},
                "SPAWN":{"layout":["split","stack"],"agent":std::iter::once(AgentKind::Shell).chain(AgentKind::all_agents().iter().copied()).collect::<Vec<_>>(),"optional":["target or region","dir for split"]},
                "dir":["left","right","up","down"],"step":["larger","smaller","equal"],
                "region":["top","bottom","left","right","top_left","top_right","bottom_left","bottom_right"],
                "example":{"op":"preview","steps":[{"act":"UI","op":"split","dir":"right"},{"act":"UI","op":"zoom"}]},
                "forbidden":["EXEC","close","current replacement","task","cwd","mode"]
            })),
            Request::Preview { steps } => {
                let (plan, tree) = prepare(&self.layout, &self.registry, steps)?;
                Ok(
                    json!({"steps":plan.pending,"focused":tree.focused.to_string(),"pane_count":tree.pane_count(),"zoomed":tree.zoomed.map(|id|id.to_string()),"hidden":tree.hidden.iter().map(ToString::to_string).collect::<Vec<_>>()}),
                )
            }
            Request::Apply { steps, .. } => {
                let (plan, _) = prepare(&self.layout, &self.registry, steps)?;
                self.apply_plan(plan, "")?;
                Ok(Value::Null)
            }
            Request::Switch { project, .. } => self.switch_to(&project).map(|_| Value::Null),
            Request::Create { project, .. } => self
                .project_request(Project::New(projects::name(&project)?))
                .map(|_| Value::Null),
            Request::Save { project, .. } => self
                .project_request(Project::Save(projects::name(&project)?))
                .map(|_| Value::Null),
            Request::Move { project, panes, .. } => {
                ensure!(!panes.is_empty(), "请指定面板");
                let ids = panes
                    .iter()
                    .map(|n| pane(&self.layout, n))
                    .collect::<Result<_>>()?;
                self.project_request(Project::Move(ids, projects::name(&project)?))?;
                Ok(Value::Null)
            }
            Request::Rename {
                pane: id, title, ..
            } => {
                ensure!(!title.chars().any(char::is_control), "标题含有控制字符");
                self.commit_name(Some(pane(&self.layout, &id)?), "", &title)?;
                self.save_projects();
                Ok(Value::Null)
            }
            Request::Handoff { pane:id, agent, note, .. } => {
                let id = pane(&self.layout, &id)?;
                ensure!(self.window.is_some(), "请先打开窗口确认交接");
                let session_id = self.offer_handoff(id, Some(agent), &note)?;
                Ok(json!({"status":"pending_confirmation","session_id":session_id,"source":id.to_string(),"target":agent.as_str()}))
            }
            Request::Fork { pane: id, .. } => {
                let new = self.fork_pane(pane(&self.layout, &id)?)?;
                Ok(json!({"created":new.to_string()}))
            }
        }
    }
    pub(in crate::ui::controller) fn agent_response(&mut self, raw: &[u8], sent: Instant) -> Value {
        if let Some(r)=&self.remote {
            return json!({"ok":false,"code":"remote_active","host":r.host,"session":r.name,"connected":r.ready});
        }
        let req: Request = match serde_json::from_slice(raw) {
            Ok(r) => r,
            Err(e) => return json!({"ok":false,"code":"invalid_request","error":e.to_string()}),
        };
        let revision = match &req {
            Request::State {} | Request::Capabilities {} | Request::Preview { .. } => None,
            Request::Apply { revision, .. }
            | Request::Switch { revision, .. }
            | Request::Create { revision, .. }
            | Request::Move { revision, .. }
            | Request::Save { revision, .. }
            | Request::Rename { revision, .. }
            | Request::Handoff { revision, .. }
            | Request::Fork { revision, .. } => Some(revision),
        };
        if let Some(rev) = revision {
            if sent.elapsed() > Duration::from_secs(10) {
                return json!({"ok":false,"code":"expired"});
            }
            if self.agent_busy() {
                return json!({"ok":false,"code":"busy"});
            }
            if self.snapshot_for_agent()["revision"] != rev.as_str() {
                return json!({"ok":false,"code":"stale","error":"请重新查询当前状态"});
            }
        }
        match self.agent_action(req) {
            Ok(result) => json!({"ok":true,"result":result,"state":self.snapshot_for_agent()}),
            Err(e) => {
                json!({"ok":false,"code":"rejected","error":e.to_string(),"state":self.snapshot_for_agent()})
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn agent_dry_run_is_isolated() {
        let tree = LayoutTree::new();
        let split = json!({"act":"UI","op":"split","dir":"right"});
        let (_, next) = prepare(
            &tree,
            &nlsh_layout::PaneRegistry::new(),
            vec![split.clone(), json!({"act":"UI","op":"zoom"})],
        )
        .unwrap();
        assert_eq!(next.pane_count(), 2);
        assert_eq!(next.zoomed, Some(next.focused));
        for invalid in [
            json!({"act":"EXEC","cmd":"pwd","pane":"cur"}),
            json!({"act":"UI","op":"close"}),
            json!({"act":"UI","op":"zoom","pane":"p9"}),
            json!({"act":"SPAWN","agent":"pi","layout":"current"}),
            json!({"act":"SPAWN","agent":"shell","layout":"split","task":"pwd"}),
            json!({"act":"UI","op":"hide","cmd":"ignored"}),
        ] {
            assert!(prepare(
                &tree,
                &nlsh_layout::PaneRegistry::new(),
                vec![split.clone(), invalid]
            )
            .is_err())
        }
        assert_eq!(tree.pane_count(), 1);
    }
}
