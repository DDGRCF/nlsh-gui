//! 使用真实布局树回放 JSONL。只记录命令与启动意图，绝不创建 PTY 或执行命令。
use anyhow::{ensure, Context, Result};
use nlsh_core::{AgentKind, ModelIntent, PaneId, SpawnLayout};
use nlsh_layout::LayoutTree;
use serde_json::{json, Value};
use std::io::{self, BufRead};

fn resolve(tree: &LayoutTree, name: &str) -> Result<PaneId> {
    if name == "cur" {
        return Ok(tree.focused);
    }
    PaneId::parse(name)
        .filter(|id| tree.contains(*id))
        .context("面板不存在")
}

fn apply(tree: &mut LayoutTree, intent: &ModelIntent, effects: &mut Vec<Value>) -> Result<()> {
    match intent {
        ModelIntent::Ui {
            pane,
            op,
            target,
            region,
            dir,
            step,
        } => {
            let id = resolve(tree, pane)?;
            let to = target.as_deref().map(|s| resolve(tree, s)).transpose()?;
            let result = tree.apply_ui(id, *op, to, *region, *dir, *step)?;
            if let Some(new_id) = result.spawned {
                effects.push(json!(["shell", new_id.to_string(), id.to_string()]));
            }
            if let Some(id) = result.closed {
                effects.push(json!(["close", id.to_string()]));
            }
        }
        ModelIntent::Seq { steps } => {
            for step in steps {
                apply(tree, step, effects)?;
            }
        }
        ModelIntent::Spawn {
            layout,
            dir,
            region,
            target,
            agent,
            cwd,
            mode,
            task,
        } => {
            let to = target.as_deref().map(|s| resolve(tree, s)).transpose()?;
            let base = to.unwrap_or(tree.focused);
            let id = tree.apply_spawn(*layout, *dir, *region, to);
            if *layout == SpawnLayout::Split
                && *agent == AgentKind::Shell
                && cwd.is_none()
                && mode.is_none()
                && task.is_none()
            {
                effects.push(json!(["shell", id.to_string(), base.to_string()]));
            } else {
                effects.push(json!([
                    "spawn",
                    id.to_string(),
                    base.to_string(),
                    agent,
                    cwd,
                    mode,
                    task
                ]));
            }
        }
        ModelIntent::Exec { pane, cmd } => {
            effects.push(json!(["exec", resolve(tree, pane)?.to_string(), cmd]))
        }
        ModelIntent::Abort { pane } => {
            effects.push(json!(["abort", resolve(tree, pane)?.to_string()]))
        }
        ModelIntent::Select { .. } | ModelIntent::Ensure { .. } | ModelIntent::Clarify { .. } => anyhow::bail!("语义动作需要应用层面板状态"),
        ModelIntent::Handoff { pane, agent } => effects.push(json!(["handoff", pane, agent])),
        ModelIntent::Ignore => effects.push(json!(["ignore"])),
    }
    ensure!(tree.contains(tree.focused), "焦点失效");
    Ok(())
}

fn result(initial: &LayoutTree, value: &Value) -> Result<(String, Vec<Value>)> {
    let mut tree = initial.clone();
    let mut effects = Vec::new();
    let intent = ModelIntent::parse(&value.to_string())?;
    apply(&mut tree, &intent, &mut effects)?;
    Ok((format!("{tree:?}"), effects))
}

fn replay(row: Value) -> Result<Value> {
    let mut tree = LayoutTree::new();
    for action in row["setup"].as_array().context("缺少初始操作")? {
        apply(
            &mut tree,
            &ModelIntent::parse(&action.to_string())?,
            &mut vec![],
        )?;
    }
    let mut panes = tree
        .all_rects()
        .into_iter()
        .map(|(id, r)| {
            json!({
                "id":id.to_string(),"is_cur":tree.focused==id,"region":r.region_label()
            })
        })
        .collect::<Vec<_>>();
    panes.sort_by_key(|p| p["id"].to_string());
    let mut out = json!({"panes":panes,"zoomed":tree.zoomed.map(|p| p.to_string())});
    if !row["target"].is_null() {
        let expected = result(&tree, &row["target"])?;
        if let Some(prediction) = row.get("prediction") {
            out["matches"] =
                json!(result(&tree, prediction).is_ok_and(|actual| actual == expected));
        }
    }
    Ok(out)
}

fn main() -> Result<()> {
    for (i, line) in io::stdin().lock().lines().enumerate() {
        let out =
            replay(serde_json::from_str(&line?)?).with_context(|| format!("第 {} 条", i + 1))?;
        println!("{out}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_command_and_destination_without_executing() {
        let setup = json!([{"act":"UI","op":"split","pane":"cur","dir":"right"}]);
        let target = json!({"act":"EXEC","pane":"p2","cmd":"git status"});
        for (pane, cmd, ok) in [
            ("cur", "git status", true),
            ("p1", "git status", false),
            ("p2", "git diff", false),
            ("p99", "git status", false),
        ] {
            let prediction = json!({"act":"EXEC","pane":pane,"cmd":cmd});
            let row = json!({"setup":setup,"target":target,"prediction":prediction});
            assert_eq!(replay(row).unwrap()["matches"], ok);
        }
    }

    #[test]
    fn shell_split_requires_same_directory_source() {
        let mut row = json!({
            "setup":[{"act":"UI","pane":"cur","op":"split","dir":"down"}],
            "target":{"act":"UI","pane":"p1","op":"split","dir":"right"},
            "prediction":{"act":"SPAWN","layout":"split","target":"p1","dir":"right","agent":"shell"}
        });
        assert_eq!(replay(row.clone()).unwrap()["matches"], true);
        row["prediction"]["cwd"] = json!("/tmp");
        assert_eq!(replay(row).unwrap()["matches"], false);
    }

    #[test]
    fn compare_final_layout_with_dynamic_focus() {
        let row = json!({
            "setup":[{"act":"UI","pane":"cur","op":"split","dir":"down"}],
            "target":{"act":"SEQ","steps":[
                {"act":"UI","pane":"p1","op":"focus"},
                {"act":"UI","pane":"cur","op":"zoom"}
            ]},
            "prediction":{"act":"UI","pane":"p1","op":"zoom"}
        });
        assert_eq!(replay(row).unwrap()["matches"], true);
    }
}
