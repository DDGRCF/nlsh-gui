//! 在与 GUI 相同的摘要路径上逐条评测。参数为 JSONL 输入文件和 GGUF 文件。
use anyhow::{Context, Result};
use nlsh_brain::{BrainHandle, SummaryOutcome};
use nlsh_core::{AgentKind, AppConfig, LoadOverrides, PaneId};
use serde::Deserialize;
use std::io::{BufRead, BufReader};

#[derive(Deserialize)]
struct Sample {
    agent: String,
    cwd: String,
    tail: Vec<String>,
    summary: String,
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let data = std::fs::File::open(args.next().context("缺少评测数据")?)?;
    let cfg = AppConfig::load(&LoadOverrides {
        config: Some("/dev/null".into()),
        model: Some(args.next().context("缺少 GGUF 路径")?.into()),
        ..Default::default()
    })?;
    let brain = BrainHandle::from_config(&cfg)?;
    let rt = tokio::runtime::Runtime::new()?;
    for (i, line) in BufReader::new(data).lines().enumerate() {
        let row: Sample = serde_json::from_str(&line?)?;
        let agent = AgentKind::from_name(&row.agent).context("未知 Agent")?;
        let start = std::time::Instant::now();
        let text = match rt.block_on(brain.summarize_pane(PaneId(1), agent, &row.cwd, &row.tail))? {
            (_, SummaryOutcome::Ready(t)) => t,
            _ => anyhow::bail!("第 {} 条被抢占", i + 1),
        };
        println!(
            "{}\t{}\t{}\t{}\t{}",
            i + 1,
            row.agent,
            row.summary,
            text,
            start.elapsed().as_millis()
        );
    }
    brain.shutdown();
    Ok(())
}
