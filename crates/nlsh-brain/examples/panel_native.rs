//! 使用 GUI 本地推理与语法约束评测已按显示优先级排列的面板题。只输出预测，不执行。
use anyhow::{Context, Result};
use nlsh_brain::{InferenceBackend, LocalDualEngine, build_env_prefix, build_turn_input};
use nlsh_core::{AppConfig, EnvSnapshot, LoadOverrides};
use serde_json::Value;
use std::io::{self, BufRead};

fn main() -> Result<()> {
    let cfg = AppConfig::load(&LoadOverrides {
        config: Some("/dev/null".into()),
        model: Some(std::env::args_os().nth(1).context("缺少 GGUF 路径")?.into()),
        ..Default::default()
    })?;
    let mut engine = LocalDualEngine::load(&cfg)?;
    for line in io::stdin().lock().lines() {
        let mut row: Value = serde_json::from_str(&line?)?;
        let mut block = String::from("PANES:\n");
        for p in row["panes"]
            .as_array()
            .context("缺少面板列表")?
            .iter()
            .take(8)
        {
            let field = |key: &str| p[key].as_str().unwrap_or_default();
            let star = if p["is_cur"] == true { "*" } else { "" };
            block.push_str(&format!(
                "{}{}({},{},{},{}): {}\n",
                field("id"),
                star,
                field("region"),
                field("activity"),
                field("agent"),
                field("ctx"),
                field("title").chars().take(24).collect::<String>()
            ));
        }
        let env = EnvSnapshot {
            cwd: row["pwd"].as_str().unwrap_or(".").into(),
            files: serde_json::from_value(row["ls"].clone())?,
            ..Default::default()
        };
        engine.update_env_prefix(&build_env_prefix(&block, &env), &env)?;
        let input = row["input"].as_str().context("缺少指令")?;
        let turn = build_turn_input(&[], input, None);
        let start = std::time::Instant::now();
        match engine.infer_intent(&turn, &[], input) {
            Ok(pred) => row["prediction"] = serde_json::to_value(pred)?,
            Err(err) => {
                row["prediction"] = Value::Null;
                row["error"] = err.to_string().into();
            }
        }
        row["elapsed_ms"] = (start.elapsed().as_millis() as u64).into();
        println!("{row}");
    }
    Ok(())
}
