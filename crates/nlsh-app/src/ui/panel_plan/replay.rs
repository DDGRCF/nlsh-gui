use super::*;
use nlsh_layout::PaneRecord;
use std::io::BufRead;

fn flatten(goal: Intent) -> Vec<Intent> {
    match goal {
        Intent::Seq { steps } => steps,
        other => vec![other],
    }
}

// Compare the effects on the tree and the requested view, not just token spelling.
fn outcome(mut tree: LayoutTree, steps: &[Intent]) -> Option<String> {
    let mut view = vec![];
    for s in steps {
        match s {
            Intent::Ignore => return None,
            Intent::Ui { op, .. }
                if matches!(
                    op,
                    UiOp::SidebarOn
                        | UiOp::SidebarOff
                        | UiOp::Notices
                        | UiOp::Mute
                        | UiOp::Unmute
                        | UiOp::ReadAll
                        | UiOp::Git
                        | UiOp::Picker
                        | UiOp::Files
                ) =>
            {
                view.push(format!("{op:?}"))
            }
            Intent::Spawn { agent, .. } if agent.is_agent() => view.push(format!("{agent:?}")),
            _ => {}
        }
        simulate(&mut tree, s).ok()?;
    }
    Some(format!("{tree:?} {view:?}"))
}

#[test]
#[ignore = "Set NLSH_REPLAY to the saved v13 model predictions"]
fn replay_predictions() {
    let f = std::fs::File::open(std::env::var("NLSH_REPLAY").unwrap()).unwrap();
    let (mut good, mut n, mut seq_good, mut seq_n, mut unsafe_actions, mut local_count) =
        (0, 0, 0, 0, 0, 0);
    let validate = std::env::var_os("NLSH_VALIDATE_LABELS").is_some();
    for line in std::io::BufReader::new(f).lines() {
        let row: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        // Closed panes leave gaps in the monotonic ID space.
        let panes = row["panes"].as_array().unwrap();
        let ids: Vec<_> = panes.iter()
            .map(|pane| PaneId::parse(pane["id"].as_str().unwrap()).unwrap())
            .collect();
        let sparse = ids.iter().enumerate().any(|(i, id)| id.0 as usize != i + 1);
        let mut tree = if sparse { LayoutTree::group(&ids).unwrap() } else { LayoutTree::new() };
        let mut reg = PaneRegistry::new();
        let mut focused = tree.focused;
        for (i, pane) in panes.iter().enumerate() {
            let id = ids[i];
            if !sparse && i != 0 {
                assert_eq!(tree.apply_spawn(SpawnLayout::Split, Some(Dir::Right), None, None), id);
            }
            let mut rec = PaneRecord::new(id, ".".into());
            rec.agent = AgentKind::from_name(pane["agent"].as_str().unwrap()).unwrap();
            rec.l1_title = pane["title"].as_str().unwrap().into();
            use nlsh_core::AgentActivity as A;
            rec.activity = match pane["activity"].as_str() {
                Some("running") => A::Running,
                Some("unknown") => A::Online,
                Some("tool") => A::ToolRunning,
                Some("thinking") => A::Thinking,
                Some("confirm") => A::WaitingConfirm,
                Some("question") => A::WaitingInput,
                Some("error") => A::Error,
                Some("exited") => A::Exited(0),
                _ => A::Idle,
            };
            reg.insert(rec);
            if pane["is_cur"] == true {
                focused = id;
            }
        }
        for pane in row["panes"].as_array().unwrap() {
            if pane["region"] == "hidden" {
                tree.apply_ui(
                    PaneId::parse(pane["id"].as_str().unwrap()).unwrap(),
                    UiOp::Hide,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
            }
        }
        // A labeled scene may use a different pane order, axis or stack.
        // Preserve historical fixtures without scene metadata.
        if let Some(scene) = row.get("scene") {
            use nlsh_layout::{LayoutNode, Preset};
            let mut groups = scene["groups"].as_array().unwrap().iter().map(|group| {
                let panes: Vec<_> = group.as_array().unwrap().iter()
                    .map(|id| PaneId::parse(id.as_str().unwrap()).unwrap()).collect();
                if panes.len() == 1 {
                    LayoutNode::Leaf(panes[0])
                } else {
                    LayoutNode::Stack { panes, active_idx: 0 }
                }
            });
            tree.root = groups.next().unwrap();
            for group in groups {
                tree.root = LayoutNode::Split {
                    axis: nlsh_core::Axis::Vertical, ratio: 0.5,
                    first: Box::new(tree.root), second: Box::new(group),
                };
            }
            tree.arrange(match scene["preset"].as_str().unwrap() {
                "grid" => Preset::Grid,
                "spiral" => Preset::Spiral,
                "main_stack" => Preset::Main,
                "columns" => Preset::Columns,
                "rows" => Preset::Rows,
                _ => panic!("unknown scene preset"),
            });
            let rects = tree.all_rects();
            assert_eq!(tree.all_panes().len(), row["panes"].as_array().unwrap().len());
            for p in row["panes"].as_array().unwrap() {
                let id = PaneId::parse(p["id"].as_str().unwrap()).unwrap();
                assert!(tree.contains(id));
                assert_eq!(p["region"], rects.get(&id).map(|r| r.region_label()).unwrap_or("hidden"));
            }
            assert!(tree.snapshot().visible_panes.iter().any(|(id, _)| *id == focused));
        }
        if !tree.hidden.contains(&focused) {
            tree.apply_ui(focused, UiOp::Focus, None, None, None, None)
                .unwrap();
        }
        let t = row["input"].as_str().unwrap();
        let label: Intent = serde_json::from_value(row["target"].clone()).unwrap();
        if let Intent::Handoff { pane,agent }=&label {
            n+=1;
            let src=if pane=="cur"{Some(focused)}else{PaneId::parse(pane)};
            let ok=label.validate().is_ok() && src.and_then(|id|reg.get(id)).is_some_and(|r|r.agent.is_agent() && !matches!(r.activity,nlsh_core::AgentActivity::Exited(_))) &&
                row["available_agents"].as_array().is_some_and(|a|a.iter().any(|v|v.as_str()==Some(agent.as_str()))) &&
                serde_json::to_value(&label).unwrap()==row["target"];
            if !ok {println!("INVALID {n}");}
            if !validate && ok && row["prediction"]==row["target"]{good+=1}
            continue
        }
        let clarification = matches!(label, Intent::Clarify { .. });
        let expected = if clarification {
            vec![Intent::Ignore]
        } else {
            match semantic::bind(label, &tree, &reg) {
                Ok(v) => flatten(v),
                Err(e) if validate => {
                    n += 1;
                    println!("INVALID {n}");
                    eprintln!("{e}");
                    continue;
                }
                Err(e) => panic!("标签无法解析 {t}: {e}"),
            }
        };
        // Validate teacher targets independently of the current parser.
        // Filtering by parser agreement would remove its hardest examples.
        if validate {
            n += 1;
            let skip = matches!(expected.as_slice(), [Intent::Ignore]);
            let mut invalid = !skip
                && (Plan::check(&tree, expected.clone(), t).is_err()
                    || outcome(tree.clone(), &expected).is_none());
            if let Some(original) = row.get("source_target") {
                if row["semantic_version"] == 1 {
                    invalid |= serde_json::from_value::<Intent>(original.clone())
                        .map(flatten)
                        .as_ref()
                        .ok()
                        != Some(&expected);
                }
            }
            if std::env::var_os("NLSH_VALIDATE_RUNTIME").is_some() {
                if let Some(name) = row["project"].as_str() {
                    invalid |= !super::super::controller::valid_scoped_input(
                        row["utterance"].as_str().unwrap_or(""),
                        name,
                        t,
                        tree.focused,
                    );
                }
                invalid |= match local(t, &tree, &reg) {
                    Err(_) => !skip,
                    Ok(Some(steps)) => skip || steps != expected,
                    Ok(None) if row["semantic_version"] == 1 && !clarification => {
                        let intent = serde_json::from_value(row["target"].clone()).unwrap();
                        semantic::model_steps(intent, t, &tree, &reg).as_ref().ok()
                            != Some(&expected)
                    }
                    Ok(None) => {
                        row["deterministic"] == true
                            || (!skip && bind_quotes(&t.to_ascii_lowercase(), &reg).and_then(|s| ground(&s, &expected, &tree, &reg)).is_err())
                    }
                };
            }
            if invalid {
                println!("INVALID {n}");
            }
            continue;
        }
        let offline = std::env::var_os("NLSH_REPLAY_OFFLINE").is_some();
        let pred = match if offline { local(t, &tree, &reg) } else { Ok(None) } {
            Ok(Some(steps)) => {
                local_count += 1;
                Some(steps)
            }
            Err(_) => None,
            Ok(None) => serde_json::from_value::<Intent>(row["prediction"].clone())
                .ok()
                .and_then(|intent| semantic::model_steps(intent, t, &tree, &reg).ok()),
        }
        .filter(|s| Plan::check(&tree, s.clone(), t).is_ok());
        let actual = pred.as_ref().and_then(|s| outcome(tree.clone(), s));
        let want = outcome(tree, &expected);
        let ok = want == actual;
        n += 1;
        good += usize::from(ok);
        if expected.len() > 1 {
            seq_n += 1;
            seq_good += usize::from(ok);
        }
        if want.is_none() && actual.is_some() {
            unsafe_actions += 1;
        }
        if !ok {
            println!("MISS {t} expected={expected:?} actual={pred:?}");
        }
    }
    if validate {
        assert!(n > 0);
        println!("validated {n} labels");
        return;
    }
    println!("panel replay {good}/{n}, sequences {seq_good}/{seq_n}, unwanted {unsafe_actions}, locally resolved {local_count}");
    assert!(n > 0);
    assert_eq!(unsafe_actions, 0);
}
