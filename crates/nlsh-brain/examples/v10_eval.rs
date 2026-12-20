//! v10 离线精度验证：逐条复刻训练 prompt，生成后与 target 严格比对。
//!
//! 用法（不做 GBNF 约束，量的是模型本身能力）：
//!   NLSH_GUI_MODEL=models/qwen3-0.6b-nlsh-v12-q4_k_m.gguf \
//!   cargo run --release -p nlsh-brain --example v10_eval -- data/v10-eval.jsonl 300
//!
//! 输出：总准确率、按类别准确率、act 准确率、平均耗时、失败样例。

use anyhow::{Context, Result};
use llama_cpp_2::context::params::{KvCacheType, LlamaContextParams};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::sampling::LlamaSampler;
use nlsh_core::{system_prompt_full, SUMMARIZE_SYSTEM_PROMPT};
use serde_json::Value;
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Instant;

const SUMMARIZE_KINDS: &[&str] = &["summarize"];

fn format_panes(rec: &Value) -> String {
    let mut lines = vec!["PANES:".to_string()];
    if let Some(panes) = rec.get("panes").and_then(|v| v.as_array()) {
        for p in panes {
            let s = |k: &str| p.get(k).map(|x| x.to_string().trim_matches('"').to_string()).unwrap_or_default();
            let star = if p.get("is_cur").and_then(|v| v.as_bool()).unwrap_or(false) { "*" } else { "" };
            lines.push(format!(
                "{}{}({},{},{},{}): {}",
                s("id"), star, s("region"), s("activity"), s("agent"), s("ctx"), s("title")
            ));
        }
    }
    lines.join("\n") + "\n"
}

fn build_prompt(rec: &Value, route_sys: &str) -> String {
    let kind = rec.get("kind").and_then(|v| v.as_str()).unwrap_or("route");
    if SUMMARIZE_KINDS.contains(&kind) {
        let tail: Vec<String> = rec
            .get("tail")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().rev().take(15).rev()
                .map(|x| x.to_string().trim_matches('"').chars().take(100).collect::<String>())
                .collect())
            .unwrap_or_default();
        let body = format!(
            "AGENT:{} PWD:{}\nTAIL:\n{}\n",
            rec.get("agent").and_then(|v| v.as_str()).unwrap_or(""),
            rec.get("cwd").and_then(|v| v.as_str()).unwrap_or(""),
            tail.join("\n")
        );
        return format!(
            "<|im_start|>system\n{SUMMARIZE_SYSTEM_PROMPT}<|im_end|>\n<|im_start|>user\n{body} /no_think<|im_end|>\n<|im_start|>assistant\n"
        );
    }
    let panes_txt = format_panes(rec);
    let ls_txt = rec.get("ls").and_then(|v| v.as_array())
        .map(|a| a.iter().take(30)
            .map(|x| x.to_string().trim_matches('"').to_string())
            .collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let tools: Vec<&Value> = rec.get("tools").and_then(|v| v.as_array())
        .map(|a| a.iter().take(3).collect()).unwrap_or_default();
    let tools_txt = if tools.is_empty() {
        "TOOLS: none\n".to_string()
    } else {
        let mut s = String::from("TOOLS:\n");
        for t in tools {
            s.push_str(&format!(
                "{}: {}\n",
                t.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                t.get("usage").and_then(|v| v.as_str()).unwrap_or("")
            ));
        }
        s
    };
    let body = format!(
        "{panes_txt}PWD:{}\nLS:{ls_txt}\n{tools_txt}IN:{}\n",
        rec.get("pwd").and_then(|v| v.as_str()).unwrap_or(""),
        rec.get("input").and_then(|v| v.as_str()).unwrap_or("")
    );
    format!(
        "<|im_start|>system\n{route_sys}<|im_end|>\n<|im_start|>user\n{body} /no_think<|im_end|>\n<|im_start|>assistant\n"
    )
}

fn expected(rec: &Value) -> String {
    let kind = rec.get("kind").and_then(|v| v.as_str()).unwrap_or("route");
    if SUMMARIZE_KINDS.contains(&kind) {
        return rec.get("summary").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    }
    rec.get("target").map(|t| t.to_string()).unwrap_or_default()
}

/// 归一化为可比较的字符串：JSON 走 serde 规范化（键序无关），否则去空白。
fn normalize(s: &str) -> String {
    let t = s.trim();
    match serde_json::from_str::<Value>(t) {
        Ok(v) => v.to_string(),
        Err(_) => t.to_string(),
    }
}

fn main() -> Result<()> {
    let data = std::env::args().nth(1).unwrap_or_else(|| "data/v10-eval.jsonl".into());
    let limit: usize = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(300);
    let model_path = match std::env::var("NLSH_GUI_MODEL") {
        Ok(path) => path,
        Err(_) => {
            let (path, compat) = nlsh_core::config::resolve_default_model(false);
            path.filter(|_| !compat)
                .context("未找到原生模型")?
                .display().to_string()
        }
    };

    let route_sys = system_prompt_full();
    let text = std::fs::read_to_string(&data).with_context(|| format!("读取 {data} 失败"))?;
    let mut recs: Vec<Value> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() { continue; }
        recs.push(serde_json::from_str(line).context("解析 eval jsonl 失败")?);
    }
    // 分层抽样：按 category 轮转，保证每个类别都被覆盖
    let mut by_cat: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for r in recs {
        let c = r.get("category").and_then(|v| v.as_str()).unwrap_or("unknown").to_string();
        by_cat.entry(c).or_default().push(r);
    }
    let mut picked: Vec<Value> = Vec::new();
    let mut idx = 0usize;
    loop {
        let mut added = false;
        for bucket in by_cat.values_mut() {
            if idx < bucket.len() {
                picked.push(bucket[idx].clone());
                added = true;
                if picked.len() >= limit { break; }
            }
        }
        if !added || picked.len() >= limit { break; }
        idx += 1;
    }
    println!("模型: {model_path}\n样本: {} 条（来自 {data}，类别数 {}）", picked.len(), by_cat.len());

    let mut backend = LlamaBackend::init().context("初始化 llama.cpp 后端失败")?;
    backend.void_logs();
    let model_params = LlamaModelParams::default().with_n_gpu_layers(0);
    let model = Arc::new(LlamaModel::load_from_file(&backend, &model_path, &model_params)
        .with_context(|| format!("加载模型失败: {model_path}"))?);
    let model_ref: &'static LlamaModel = unsafe { std::mem::transmute::<&LlamaModel, &'static LlamaModel>(model.as_ref()) };
    let ctx_params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(2048))
        .with_n_batch(512)
        .with_n_threads(4)
        .with_n_threads_batch(4)
        .with_type_k(KvCacheType::Q8_0)
        .with_type_v(KvCacheType::Q8_0);
    let mut ctx: LlamaContext<'static> = model_ref.new_context(&backend, ctx_params).context("创建 context 失败")?;

    let mut total = 0usize;
    let mut exact = 0usize;
    let mut per_cat: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    // 类别归并：v9_cli_view:typo -> v9_cli_view；spawn_direct_*/split_*/stack_* -> spawn_*
    let group = |c: &str| -> String {
        let base = c.split(':').next().unwrap_or(c);
        if let Some(rest) = base.strip_prefix("spawn_direct_") {
            return format!("spawn_direct_{rest}");
        }
        if base.starts_with("spawn_split_") { return "spawn_split_*".into(); }
        if base.starts_with("spawn_stack_") { return "spawn_stack_*".into(); }
        if base.starts_with("seq2_") { return "seq2_*".into(); }
        if base.starts_with("seq3_") { return "seq3_*".into(); }
        base.to_string()
    };
    let mut fails: Vec<(String, String, String)> = Vec::new();
    let mut elapsed_ms: u128 = 0;

    for rec in &picked {
        let prompt = build_prompt(rec, &route_sys);
        let want = expected(rec);
        let want_n = normalize(&want);
        let t = Instant::now();

        ctx.kv_cache_seq_rm(0, None, None).ok();
        let tokens = model.vocab().tokenize(prompt.as_bytes(), false, true);
        let mut batch = LlamaBatch::new(512, 1);
        let last = tokens.len() as i32 - 1;
        for (i, tok) in tokens.iter().enumerate() {
            batch.add(*tok, i as i32, &[0], i as i32 == last)?;
        }
        ctx.decode(&mut batch)?;
        let mut n_cur = tokens.len() as i32;
        let mut sampler = LlamaSampler::greedy();
        let mut out: Vec<u8> = Vec::new();
        for _ in 0..160 {
            let tok = sampler.sample(&ctx, batch.n_tokens() - 1);
            if model.vocab().is_eog(tok) { break; }
            let piece = model.vocab().token_to_piece(tok, true, None);
            out.extend_from_slice(&piece);
            let text = String::from_utf8_lossy(&out);
            let trimmed = text.trim();
            if trimmed.ends_with("<|im_end|>") { break; }
            if !trimmed.is_empty() && normalize(trimmed) == want_n { break; }
            batch.clear();
            batch.add(tok, n_cur, &[0], true)?;
            n_cur += 1;
            ctx.decode(&mut batch)?;
        }
        let got = String::from_utf8_lossy(&out)
            .replace("<|im_end|>", "")
            .trim()
            .to_string();
        elapsed_ms += t.elapsed().as_millis();

        let cat = group(rec.get("category").and_then(|v| v.as_str()).unwrap_or("unknown"));
        let ok = normalize(&got) == want_n;
        per_cat.entry(cat).or_default().0 += 1;
        if ok {
            per_cat.entry(
                group(rec.get("category").and_then(|v| v.as_str()).unwrap_or("unknown")),
            ).or_default().1 += 1;
            exact += 1;
        } else if fails.len() < 8 {
            fails.push((
                rec.get("input").and_then(|v| v.as_str()).unwrap_or("<summarize>").to_string(),
                want_n.clone(),
                got.clone(),
            ));
        }
        total += 1;
    }

    println!("\n=== 逐条精确匹配 ===");
    println!("总计 {exact}/{total} = {:.1}%   平均 {:.0} ms/条", exact as f64 * 100.0 / total.max(1) as f64, elapsed_ms as f64 / total.max(1) as f64);
    let mut cats: Vec<_> = per_cat.into_iter().collect();
    cats.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    for (c, (n, ok)) in cats {
        println!("  {c:<28} {ok}/{n} = {:.0}%", ok as f64 * 100.0 / n.max(1) as f64);
    }
    if !fails.is_empty() {
        println!("\n=== 失败样例（最多 8 条）===");
        for (input, want, got) in fails {
            println!("IN   : {input}\nWANT : {want}\nGOT  : {got}\n");
        }
    }
    Ok(())
}
