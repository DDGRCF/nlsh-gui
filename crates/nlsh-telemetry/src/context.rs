use nlsh_core::{AgentKind, ContextUsage};
use rusqlite::{params, Connection, OpenFlags};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

pub const TRANSCRIPT_TAIL_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranscriptSnapshot {
    pub title: Option<String>,
    pub provider: String,
    pub model: String,
    pub thinking: String,
    pub usage: Option<ContextUsage>,
    pub activity: Option<nlsh_core::AgentActivity>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileFingerprint {
    size: u64,
    mtime_nanos: u128,
}

#[derive(Debug, Default)]
pub struct FileTailCache {
    entries: HashMap<PathBuf, (FileFingerprint, TranscriptSnapshot)>,
}

impl FileTailCache {
    pub fn read_cached(
        &mut self,
        agent: AgentKind,
        path: &Path,
    ) -> Option<TranscriptSnapshot> {
        let meta = std::fs::metadata(path).ok()?;
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let fp = FileFingerprint {
            size: meta.len(),
            mtime_nanos,
        };
        if let Some((cached_fp, cached_snap)) = self.entries.get(path) {
            if *cached_fp == fp {
                return Some(cached_snap.clone());
            }
        }
        let text = read_file_tail_text(path, TRANSCRIPT_TAIL_BYTES)?;
        let mut snap = match agent {
            AgentKind::Claude => parse_claude_transcript(&text),
            AgentKind::Codex => parse_codex_transcript(&text),
            AgentKind::Agy => parse_agy_transcript(&text),
            AgentKind::Pi => parse_pi_transcript(&text),
            AgentKind::External(_) | AgentKind::OpenCode | AgentKind::Shell => TranscriptSnapshot::default(),
        };
        snap.title = match crate::titles::transcript_title(agent, &text) {
            Some(name) => nlsh_core::native_title(&name),
            None if fp.size > TRANSCRIPT_TAIL_BYTES => self.entries.get(path)
                .filter(|(old, _)| old.size < fp.size)
                .and_then(|(_, cached)| cached.title.clone()),
            None => None,
        };
        snap.activity = crate::activity::transcript_activity(agent, &text);
        if self.entries.len() > 64 {
            self.entries.clear();
        }
        self.entries.insert(path.to_path_buf(), (fp, snap.clone()));
        Some(snap)
    }
}

/// 仅 seek 并读取文件尾部最多 max_tail 字节（从首个完整换行后开始），避免大文件全量读入
pub fn read_file_tail_text(path: &Path, max_tail: u64) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let offset = len.saturating_sub(max_tail);
    if offset > 0 {
        f.seek(SeekFrom::Start(offset)).ok()?;
    }
    let mut buf = Vec::with_capacity((len - offset).min(max_tail) as usize);
    f.read_to_end(&mut buf).ok()?;
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    if offset > 0 {
        if let Some(pos) = s.find('\n') {
            s = s[pos + 1..].to_string();
        } else {
            return None;
        }
    }
    Some(s)
}

fn text_of(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").trim().to_string()
}

pub fn infer_claude_context_window(model: &str) -> u64 {
    let low = model.trim().to_ascii_lowercase();
    if low.is_empty() {
        return 0;
    }
    if low.contains("[1m]") || low.contains("1m") {
        return 1_000_000;
    }
    if low.contains("claude")
        || low.contains("sonnet")
        || low.contains("opus")
        || low.contains("haiku")
    {
        return 200_000;
    }
    0
}

pub fn infer_antigravity_context_window(model: &str) -> u64 {
    let low = model.trim().to_ascii_lowercase();
    if low.is_empty() {
        return 0;
    }
    if low.contains("gemini") {
        return 1_000_000;
    }
    infer_claude_context_window(model)
}

pub fn infer_generic_model_window(model: &str) -> u64 {
    let low = model.trim().to_ascii_lowercase();
    if low.is_empty() {
        return 0;
    }
    let claude_or_gemini = infer_antigravity_context_window(&low);
    if claude_or_gemini > 0 {
        return claude_or_gemini;
    }
    if low.contains("deepseek") {
        return 128_000;
    }
    if low.contains("gpt-5") || low.contains("o3") || low.contains("o4") {
        return 200_000;
    }
    0
}

pub fn split_antigravity_model_and_thinking(raw_model: &str) -> (String, String) {
    let trimmed = raw_model.trim();
    for suffix in ["-xhigh", "-high", "-medium", "-low"] {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            if !prefix.trim().is_empty() {
                return (
                    prefix.trim().to_string(),
                    suffix.trim_start_matches('-').to_string(),
                );
            }
        }
    }
    (trimmed.to_string(), String::new())
}

pub fn parse_claude_transcript(text: &str) -> TranscriptSnapshot {
    let mut snap = TranscriptSnapshot {
        provider: "anthropic".into(),
        ..Default::default()
    };
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() || !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if text_of(row.get("type")) != "assistant" {
            continue;
        }
        let Some(msg) = row.get("message") else {
            continue;
        };
        let model = text_of(msg.get("model"));
        if model.is_empty() || model == "<synthetic>" {
            continue;
        }
        if snap.model.is_empty() {
            snap.model = model.clone();
        }
        let Some(usage) = msg.get("usage").filter(|v| !v.is_null()) else {
            continue;
        };
        let input_tokens = usage.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
        let cache_read = usage
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cache_write = usage
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let output_tokens = usage
            .get("output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let used = input_tokens + cache_read + cache_write;
        if used > 0 {
            let max = infer_claude_context_window(&model);
            snap.usage = Some(ContextUsage {
                used_tokens: used,
                max_tokens: max,
                percent: ContextUsage::compute_percent(used, max),
                input_tokens,
                output_tokens,
                cache_read_tokens: cache_read,
                cache_write_tokens: cache_write,
                cost_usd: None,
            });
            break;
        }
    }
    snap
}

pub fn parse_codex_transcript(text: &str) -> TranscriptSnapshot {
    let mut snap = TranscriptSnapshot {
        provider: "openai".into(),
        ..Default::default()
    };
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if snap.model.is_empty() && line.contains("\"turn_context\"") {
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                if text_of(v.get("type")) == "turn_context" {
                    if let Some(p) = v.get("payload") {
                        snap.model = text_of(p.get("model"));
                        if snap.thinking.is_empty() {
                            snap.thinking = text_of(p.get("effort"));
                        }
                    }
                }
            }
        }
        if snap.usage.is_none() && line.contains("\"token_count\"") {
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                if text_of(v.get("type")) == "event_msg"
                    && text_of(v.get("payload").and_then(|p| p.get("type"))) == "token_count"
                {
                    if let Some(info) = v.get("payload").and_then(|p| p.get("info")).filter(|x| !x.is_null()) {
                        if let Some(usage) = info.get("last_token_usage").filter(|x| !x.is_null()) {
                            let input_tokens =
                                usage.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                            let output_tokens =
                                usage.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
                            let cache_read = usage
                                .get("cached_input_tokens")
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            let mut used =
                                usage.get("total_tokens").and_then(Value::as_u64).unwrap_or(0);
                            if used == 0 {
                                used = input_tokens;
                            }
                            if used > 0 {
                                let max = info
                                    .get("model_context_window")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                snap.usage = Some(ContextUsage {
                                    used_tokens: used,
                                    max_tokens: max,
                                    percent: ContextUsage::compute_percent(used, max),
                                    input_tokens,
                                    output_tokens,
                                    cache_read_tokens: cache_read,
                                    cache_write_tokens: 0,
                                    cost_usd: None,
                                });
                            }
                        }
                    }
                }
            }
        }
        if !snap.model.is_empty() && snap.usage.is_some() {
            break;
        }
    }
    snap
}

pub fn parse_agy_transcript(text: &str) -> TranscriptSnapshot {
    let mut raw_model = String::new();
    let mut usage_out = None;
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() || !line.contains("\"PLANNER_RESPONSE\"") {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if text_of(rec.get("type")) != "PLANNER_RESPONSE" {
            continue;
        }
        let model = text_of(rec.get("model"));
        if raw_model.is_empty() && !model.is_empty() {
            raw_model = model.clone();
        }
        let input_tokens = rec.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
        let output_tokens = rec.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
        let cache_read = rec
            .get("cache_read_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let used = input_tokens + cache_read;
        if used > 0 {
            let mref = if model.is_empty() { &raw_model } else { &model };
            let max = infer_antigravity_context_window(mref);
            usage_out = Some(ContextUsage {
                used_tokens: used,
                max_tokens: max,
                percent: ContextUsage::compute_percent(used, max),
                input_tokens,
                output_tokens,
                cache_read_tokens: cache_read,
                cache_write_tokens: 0,
                cost_usd: None,
            });
            break;
        }
    }
    let (model, thinking) = split_antigravity_model_and_thinking(&raw_model);
    TranscriptSnapshot {
        provider: "antigravity".into(),
        model,
        thinking,
        usage: usage_out,
        title: None,
        activity: None,
    }
}

/// 解析本机实测 Pi 树状 JSONL 末条 assistant 消息（含 provider/model/thinkingLevel/usage/cost）
pub fn parse_pi_transcript(text: &str) -> TranscriptSnapshot {
    let mut snap = TranscriptSnapshot::default();
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() || !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if text_of(row.get("type")) != "message" {
            continue;
        }
        let Some(msg) = row.get("message") else {
            continue;
        };
        if text_of(msg.get("role")) != "assistant" {
            continue;
        }
        snap.provider = text_of(msg.get("provider"));
        snap.model = text_of(msg.get("model"));
        snap.thinking = text_of(msg.get("thinkingLevel"));

        if let Some(usage) = msg.get("usage").filter(|v| !v.is_null()) {
            let input_tokens = usage.get("input").and_then(Value::as_u64).unwrap_or(0);
            let output_tokens = usage.get("output").and_then(Value::as_u64).unwrap_or(0);
            let cache_read = usage.get("cacheRead").and_then(Value::as_u64).unwrap_or(0);
            let cache_write = usage.get("cacheWrite").and_then(Value::as_u64).unwrap_or(0);
            let total_tokens = usage.get("totalTokens").and_then(Value::as_u64).unwrap_or(0);
            let used = if input_tokens + cache_read + cache_write > 0 {
                input_tokens + cache_read + cache_write
            } else {
                total_tokens
            };
            let cost_usd = usage
                .get("cost")
                .and_then(|c| c.get("total"))
                .and_then(Value::as_f64);
            if used > 0 {
                let max = infer_generic_model_window(&snap.model);
                snap.usage = Some(ContextUsage {
                    used_tokens: used,
                    max_tokens: max,
                    percent: ContextUsage::compute_percent(used, max),
                    input_tokens,
                    output_tokens,
                    cache_read_tokens: cache_read,
                    cache_write_tokens: cache_write,
                    cost_usd,
                });
                break;
            }
        }
    }
    snap
}

/// 只读查询 OpenCode SQLite 的 message 表
pub fn read_opencode_context(db_path: &Path, session_id: &str) -> TranscriptSnapshot {
    if !db_path.exists() || session_id.is_empty() {
        return TranscriptSnapshot::default();
    }
    let Ok(conn) = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    ) else {
        return TranscriptSnapshot::default();
    };
    let _ = conn.busy_timeout(Duration::from_millis(3000));
    let Ok(mut stmt) = conn.prepare(
        "SELECT COALESCE(json_extract(data,'$.providerID'), json_extract(data,'$.model.providerID'), ''),
                COALESCE(json_extract(data,'$.modelID'), json_extract(data,'$.model.modelID'), ''),
                json_extract(data,'$.tokens')
         FROM message
         WHERE session_id = ?1 AND json_extract(data,'$.role') = 'assistant'
         ORDER BY time_created DESC, id DESC LIMIT 8",
    ) else {
        return TranscriptSnapshot::default();
    };
    let Ok(mut rows) = stmt.query(params![session_id]) else {
        return TranscriptSnapshot::default();
    };
    while let Ok(Some(row)) = rows.next() {
        let provider: String = row.get(0).unwrap_or_default();
        let model: String = row.get(1).unwrap_or_default();
        let raw: String = row.get(2).unwrap_or_default();
        let Ok(tokens) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let num = |k: &str| tokens.get(k).and_then(Value::as_u64).unwrap_or(0);
        let cache_read = tokens
            .get("cache")
            .and_then(|c| c.get("read"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cache_write = tokens
            .get("cache")
            .and_then(|c| c.get("write"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let input_tokens = num("input");
        let output_tokens = num("output");
        let reasoning = num("reasoning");
        let mut total = num("total");
        if total == 0 {
            total = input_tokens + output_tokens + reasoning + cache_read + cache_write;
        }
        if total > 0 {
            let max = infer_generic_model_window(&model);
            return TranscriptSnapshot {
                provider,
                model: model.clone(),
                thinking: String::new(),
                title: None,
                activity: None,
                usage: Some(ContextUsage {
                    used_tokens: total,
                    max_tokens: max,
                    percent: ContextUsage::compute_percent(total, max),
                    input_tokens,
                    output_tokens,
                    cache_read_tokens: cache_read,
                    cache_write_tokens: cache_write,
                    cost_usd: None,
                }),
            };
        }
    }
    TranscriptSnapshot::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_all_five_context_formats() {
        let claude = parse_claude_transcript(
            r#"{"type":"assistant","message":{"model":"claude-sonnet-4","usage":{"input_tokens":2000,"cache_read_input_tokens":78000,"cache_creation_input_tokens":4000,"output_tokens":500}}}"#,
        );
        assert_eq!(claude.model, "claude-sonnet-4");
        assert_eq!(claude.usage.as_ref().unwrap().used_tokens, 84_000);
        assert_eq!(claude.usage.as_ref().unwrap().percent, Some(42));

        let codex = parse_codex_transcript(concat!(
            r#"{"type":"turn_context","payload":{"model":"gpt-5.2-codex","effort":"high"}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"model_context_window":200000,"last_token_usage":{"input_tokens":130000,"cached_input_tokens":120000,"output_tokens":6000,"total_tokens":136000}}}}"#
        ));
        assert_eq!(codex.model, "gpt-5.2-codex");
        assert_eq!(codex.thinking, "high");
        assert_eq!(codex.usage.as_ref().unwrap().percent, Some(68));

        let agy = parse_agy_transcript(
            r#"{"type":"PLANNER_RESPONSE","model":"gemini-2.5-pro-high","input_tokens":10000,"cache_read_tokens":90000,"output_tokens":800}"#,
        );
        assert_eq!(agy.model, "gemini-2.5-pro");
        assert_eq!(agy.thinking, "high");
        assert_eq!(agy.usage.as_ref().unwrap().percent, Some(10));

        let pi = parse_pi_transcript(
            r#"{"type":"message","message":{"role":"assistant","provider":"commandcode","model":"deepseek/deepseek-v4.1-flash","thinkingLevel":"medium","usage":{"input":1131,"output":144,"cacheRead":114176,"cacheWrite":0,"totalTokens":115451,"cost":{"total":0.0}}}}"#,
        );
        assert_eq!(pi.provider, "commandcode");
        assert_eq!(pi.usage.as_ref().unwrap().used_tokens, 115_307);
        assert_eq!(pi.usage.as_ref().unwrap().percent, Some(90));
    }

    #[test]
    fn read_opencode_sqlite_context_works() {
        let dir = std::env::temp_dir().join("nlsh-gui-oc-ctx-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("opencode.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
             INSERT INTO message VALUES ('m1', 's1', 100, '{\"role\":\"assistant\",\"model\":{\"providerID\":\"opencode-go\",\"modelID\":\"claude-sonnet-4\"},\"tokens\":{\"input\":5000,\"output\":500,\"reasoning\":0,\"cache\":{\"read\":15000,\"write\":0}}}');",
        )
        .unwrap();
        drop(conn);

        let snap = read_opencode_context(&db, "s1");
        assert_eq!(snap.model, "claude-sonnet-4");
        assert_eq!(snap.usage.as_ref().unwrap().used_tokens, 20_500);
        assert_eq!(snap.usage.as_ref().unwrap().percent, Some(10));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
