use crate::context::{read_file_tail_text, TRANSCRIPT_TAIL_BYTES};
use nlsh_core::{AgentKind, QuotaInfo, QuotaWindow};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CLAUDE_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
pub const CLAUDE_TOKEN_URL: &str = "https://api.anthropic.com/v1/oauth/token";
pub const CLAUDE_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
pub const CLAUDE_UA: &str = "claude-cli/2.1.346 (external, cli)";

pub const OPENCODE_USAGE_URL: &str = "https://opencode.ai/inference/go/v1/usage";
pub const BROWSER_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub fn unix_ms_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn round_pct(v: f64) -> u8 {
    v.round().clamp(0.0, 100.0) as u8
}

/// 简明 RFC3339 转 Unix 秒（仅支持 YYYY-MM-DDTHH:MM:SS(.frac)(Z|±HH:MM)）
pub fn parse_rfc3339_secs(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let min: i64 = s.get(14..16)?.parse().ok()?;
    let sec: i64 = s.get(17..19)?.parse().ok()?;

    // Howard Hinnant civil-from-days 反算
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut ts = days * 86400 + hour * 3600 + min * 60 + sec;

    let tail = &s[19..];
    if let Some(pos) = tail.find(['+', '-']) {
        let sign = if &tail[pos..=pos] == "+" { 1 } else { -1 };
        let tz = &tail[pos + 1..];
        let parts: Vec<&str> = tz.split(':').collect();
        if parts.len() == 2 {
            let oh: i64 = parts[0].parse().ok()?;
            let om: i64 = parts[1].parse().ok()?;
            ts -= sign * (oh * 3600 + om * 60);
        }
    }
    Some(ts)
}

pub fn parse_claude_usage_json(raw: &[u8], plan: &str, now_ms: i64) -> Option<QuotaInfo> {
    if raw.is_empty() {
        return None;
    }
    let root: Value = serde_json::from_slice(raw).ok()?;
    let mut info = QuotaInfo {
        provider: AgentKind::Claude,
        plan: plan.to_string(),
        updated_unix_ms: now_ms,
        ..Default::default()
    };

    let win_label = |name: &str| -> &'static str {
        match name.trim().to_ascii_lowercase().as_str() {
            "five_hour" | "5h" | "fivehour" => "5h",
            "seven_day" | "7d" | "weekly" => "7d",
            "seven_day_opus" => "7d Opus",
            "seven_day_sonnet" => "7d Sonnet",
            "daily" | "1d" | "24h" => "1d",
            _ => "",
        }
    };
    let win_order = |l: &str| match l {
        "5h" => 0,
        "1d" => 1,
        "7d" => 2,
        "7d Opus" => 3,
        "7d Sonnet" => 4,
        _ => 5,
    };
    let win_mins = |l: &str| match l {
        "5h" => 300,
        "1d" => 1440,
        "7d" | "7d Opus" | "7d Sonnet" => 7 * 1440,
        _ => 0,
    };

    let mut parse_entry = |name: &str, entry: &Value| {
        let label = win_label(name);
        if label.is_empty() {
            return;
        }
        let mut pct: Option<u8> = None;
        for key in ["utilization", "used_percent", "percent_used", "usedPercentage"] {
            if let Some(v) = entry.get(key).and_then(Value::as_f64) {
                // 仅将严格小数 (0, 1) 视为比例值，避免把 1.0% 误放大为 100%。
                let scaled = if v > 0.0 && v < 1.0 { v * 100.0 } else { v };
                pct = Some(round_pct(scaled));
                break;
            }
        }
        if pct.is_none() {
            for key in ["used_fraction", "utilization_fraction"] {
                if let Some(v) = entry.get(key).and_then(Value::as_f64) {
                    pct = Some(round_pct(v * 100.0));
                    break;
                }
            }
        }
        let Some(used_percent) = pct else { return };
        let mut resets = 0;
        for key in ["resets_at", "resetsAt", "reset_at", "reset"] {
            if let Some(v) = entry.get(key) {
                resets = match v {
                    Value::Number(n) => n.as_i64().unwrap_or(0),
                    Value::String(s) => parse_rfc3339_secs(s)
                        .or_else(|| s.trim().parse::<i64>().ok())
                        .unwrap_or(0),
                    _ => 0,
                };
                break;
            }
        }
        info.windows.push(QuotaWindow {
            label: label.to_string(),
            used_percent,
            window_minutes: win_mins(label),
            resets_at_unix_sec: resets,
        });
    };

    if let Value::Object(map) = &root {
        if info.plan.is_empty() {
            info.plan = map
                .get("plan")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
        }
        for (k, v) in map {
            match v {
                Value::Object(_) => parse_entry(k, v),
                Value::Array(items) => {
                    for it in items {
                        if let Some(name) = it
                            .get("name")
                            .or_else(|| it.get("kind"))
                            .and_then(Value::as_str)
                        {
                            parse_entry(name, it);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    info.windows.sort_by_key(|w| win_order(&w.label));
    if info.windows.is_empty() && info.plan.is_empty() {
        return None;
    }
    Some(info)
}

pub fn parse_codex_rollout_rate_limits(text: &str, fallback_ms: i64) -> Option<QuotaInfo> {
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() || !line.contains("\"rate_limits\"") {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(rl) = row.get("payload").and_then(|p| p.get("rate_limits")).filter(|v| !v.is_null()) else {
            continue;
        };
        let mut info = QuotaInfo {
            provider: AgentKind::Codex,
            plan: rl
                .get("plan_type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            updated_unix_ms: row
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(parse_rfc3339_secs)
                .map(|s| s * 1000)
                .unwrap_or(fallback_ms),
            ..Default::default()
        };
        for (key, fb) in [("primary", "5h"), ("secondary", "7d")] {
            if let Some(w) = rl.get(key).filter(|v| !v.is_null()) {
                let mins = w.get("window_minutes").and_then(Value::as_u64).unwrap_or(0);
                let label = if mins == 0 {
                    fb.to_string()
                } else if mins % (60 * 24) == 0 {
                    format!("{}d", mins / (60 * 24))
                } else if mins % 60 == 0 {
                    format!("{}h", mins / 60)
                } else {
                    format!("{mins}m")
                };
                info.windows.push(QuotaWindow {
                    label,
                    used_percent: round_pct(w.get("used_percent").and_then(Value::as_f64).unwrap_or(0.0)),
                    window_minutes: mins,
                    resets_at_unix_sec: w.get("resets_at").and_then(Value::as_i64).unwrap_or(0),
                });
            }
        }
        if let Some(c) = rl.get("credits").filter(|v| !v.is_null()) {
            if c.get("unlimited").and_then(Value::as_bool).unwrap_or(false) {
                info.summary = "Unlimited".into();
            } else if c.get("has_credits").and_then(Value::as_bool).unwrap_or(false) {
                if let Some(bal) = c.get("balance").and_then(Value::as_str) {
                    if !bal.trim().is_empty() {
                        info.summary = bal.trim().to_string();
                    }
                }
            }
        }
        if !info.windows.is_empty() || !info.summary.is_empty() {
            return Some(info);
        }
    }
    None
}

pub fn parse_agy_usage_json(raw: &[u8], active_model: &str, now_ms: i64) -> Option<QuotaInfo> {
    if raw.is_empty() {
        return None;
    }
    let root: Value = serde_json::from_slice(raw).ok()?;
    let groups = root
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(|d| d.get("groups"))
        .and_then(Value::as_array)?;

    struct Grp {
        third_party: bool,
        windows: Vec<QuotaWindow>,
    }
    let mut parsed_groups = Vec::new();
    for g in groups {
        let name = g.get("name").and_then(Value::as_str).unwrap_or("");
        let low = name.to_ascii_lowercase();
        let (short_group, third_party) = if low.contains("gemini") {
            ("Gemini".to_string(), false)
        } else if low.contains("claude") || low.contains("gpt") {
            ("Claude/GPT".to_string(), true)
        } else {
            (name.to_string(), false)
        };
        let mut items: Vec<(u8, QuotaWindow)> = Vec::new();
        for b in g
            .get("buckets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let wtxt = b.get("window").and_then(Value::as_str).unwrap_or("");
            let bname = b.get("name").and_then(Value::as_str).unwrap_or("");
            let bid = b.get("id").and_then(Value::as_str).unwrap_or("");
            let (lbl, mins, ord) = if wtxt.eq_ignore_ascii_case("5h")
                || bname.to_ascii_lowercase().contains("five hour")
                || bid.contains("5h")
            {
                ("5h".to_string(), 300, 0)
            } else if wtxt.eq_ignore_ascii_case("weekly")
                || bname.to_ascii_lowercase().contains("weekly")
                || bid.contains("weekly")
            {
                ("7d".to_string(), 7 * 1440, 1)
            } else {
                (
                    if wtxt.is_empty() { bname } else { wtxt }.to_string(),
                    0,
                    2,
                )
            };
            let Some(rem) = b
                .get("remaining_fraction")
                .and_then(Value::as_f64)
                .map(|v| v.clamp(0.0, 1.0))
            else {
                continue;
            };
            let resets = b
                .get("reset_time")
                .and_then(Value::as_str)
                .and_then(parse_rfc3339_secs)
                .unwrap_or(0);
            let full_label = if short_group.is_empty() {
                lbl
            } else {
                format!("{short_group} {lbl}")
            };
            items.push((
                ord,
                QuotaWindow {
                    label: full_label,
                    used_percent: round_pct((1.0 - rem) * 100.0),
                    window_minutes: mins,
                    resets_at_unix_sec: resets,
                },
            ));
        }
        items.sort_by_key(|(o, _)| *o);
        let windows: Vec<QuotaWindow> = items.into_iter().map(|(_, w)| w).collect();
        if !windows.is_empty() {
            parsed_groups.push(Grp {
                third_party,
                windows,
            });
        }
    }
    if parsed_groups.is_empty() {
        return None;
    }
    let mlow = active_model.to_ascii_lowercase();
    let prefer_tp = mlow.contains("claude") || mlow.contains("gpt");
    parsed_groups.sort_by_key(|g| if prefer_tp { !g.third_party } else { g.third_party });
    let mut info = QuotaInfo {
        provider: AgentKind::Agy,
        updated_unix_ms: now_ms,
        ..Default::default()
    };
    for g in parsed_groups {
        info.windows.extend(g.windows);
    }
    Some(info)
}

pub fn parse_omp_usage_json(
    raw: &[u8],
    active_provider: &str,
    active_model: &str,
    now_ms: i64,
) -> Option<QuotaInfo> {
    if raw.is_empty() {
        return None;
    }
    let root: Value = serde_json::from_slice(raw).ok()?;
    let reports = root.get("reports").and_then(Value::as_array)?;
    if reports.is_empty() {
        return None;
    }
    let active_prov_low = active_provider.trim().to_ascii_lowercase();
    let active_prefix = active_model
        .split('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    let mut groups: Vec<(bool, String, Vec<QuotaWindow>)> = Vec::new();
    for rep in reports {
        let provider = rep
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let prov_low = provider.to_ascii_lowercase();
        let preferred = (!active_prov_low.is_empty()
            && (prov_low == active_prov_low
                || prov_low.contains(&active_prov_low)
                || active_prov_low.contains(&prov_low)))
            || (!active_prefix.is_empty() && prov_low == active_prefix);
        let plan = rep
            .get("plan")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let mut wins = Vec::new();
        for lim in rep
            .get("limits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let lbl = lim
                .get("label")
                .or_else(|| lim.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("窗口");
            let pct = lim
                .get("usedPercent")
                .or_else(|| lim.get("used_percent"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let resets = lim
                .get("resetsAt")
                .or_else(|| lim.get("resets_at"))
                .and_then(Value::as_str)
                .and_then(parse_rfc3339_secs)
                .unwrap_or(0);
            wins.push(QuotaWindow {
                label: if provider.is_empty() {
                    lbl.to_string()
                } else {
                    format!("{provider} {lbl}")
                },
                used_percent: round_pct(pct),
                window_minutes: 0,
                resets_at_unix_sec: resets,
            });
        }
        if !wins.is_empty() {
            groups.push((preferred, plan, wins));
        }
    }
    if groups.is_empty() {
        return None;
    }
    groups.sort_by_key(|g| !g.0);
    let plan = if groups.len() == 1 || groups[0].0 {
        groups[0].1.clone()
    } else {
        String::new()
    };
    let windows = groups.into_iter().flat_map(|g| g.2).collect();
    Some(QuotaInfo {
        provider: AgentKind::Pi,
        plan,
        windows,
        summary: String::new(),
        updated_unix_ms: now_ms,
        stale: false,
    })
}

pub fn parse_opencode_usage_json(raw: &[u8], now_ms: i64) -> Option<QuotaInfo> {
    if raw.is_empty() {
        return None;
    }
    let root: Value = serde_json::from_slice(raw).ok()?;
    let usage = root.get("usage")?;
    let mut windows = Vec::new();
    for (key, lbl, mins) in [
        ("rolling", "5h", 300),
        ("weekly", "7d", 7 * 1440),
        ("monthly", "30d", 30 * 1440),
    ] {
        if let Some(entry) = usage.get(key).filter(|v| !v.is_null()) {
            let pct = entry.get("percent").and_then(Value::as_f64).unwrap_or(0.0);
            let resets = entry
                .get("resetsAt")
                .and_then(Value::as_str)
                .and_then(parse_rfc3339_secs)
                .unwrap_or(0);
            windows.push(QuotaWindow {
                label: lbl.to_string(),
                used_percent: round_pct(pct),
                window_minutes: mins,
                resets_at_unix_sec: resets,
            });
        }
    }
    if windows.is_empty() {
        return None;
    }
    // 最紧张窗口排前
    windows.sort_by_key(|w| std::cmp::Reverse(w.used_percent));
    Some(QuotaInfo {
        provider: AgentKind::OpenCode,
        plan: "Go".into(),
        windows,
        summary: String::new(),
        updated_unix_ms: now_ms,
        stale: false,
    })
}

/// 当本机未安装 `omp` 或其无报告时，按 Pi 当前会话的 `provider` 复用已探测到的订阅渠道额度。
pub fn map_pi_provider_quota(
    pi_provider: &str,
    quotas: &HashMap<AgentKind, QuotaInfo>,
) -> Option<QuotaInfo> {
    let p = pi_provider.trim().to_ascii_lowercase();
    if p.is_empty() {
        return None;
    }
    let target = if p.contains("anthropic") || p.contains("claude") {
        AgentKind::Claude
    } else if p.contains("codex") || p == "openai" || p.starts_with("openai-") {
        AgentKind::Codex
    } else if p.contains("opencode") {
        AgentKind::OpenCode
    } else if p.contains("gemini") || p.contains("antigravity") || p == "agy" || p == "google" {
        AgentKind::Agy
    } else {
        return None;
    };
    let mut info = quotas.get(&target)?.clone();
    info.provider = AgentKind::Pi;
    if info.plan.is_empty() {
        info.plan = target.display_name().to_string();
    } else {
        info.plan = format!("{} · {}", target.display_name(), info.plan);
    }
    Some(info)
}

#[derive(Default)]
struct ChannelState {
    value: Option<QuotaInfo>,
    last_attempt_ms: i64,
    last_success_ms: i64,
    in_flight: bool,
    failed_last: bool,
}

#[derive(Clone, Default)]
pub struct QuotaCache {
    inner: Arc<Mutex<HashMap<AgentKind, ChannelState>>>,
}

impl QuotaCache {
    pub fn peek_all(&self) -> HashMap<AgentKind, QuotaInfo> {
        let g = self.inner.lock().unwrap();
        g.iter()
            .filter_map(|(k, st)| st.value.as_ref().map(|v| (*k, v.clone())))
            .collect()
    }

    pub fn should_refresh(
        &self,
        agent: AgentKind,
        ttl_ms: i64,
        retry_backoff_ms: i64,
        now_ms: i64,
        force: bool,
    ) -> bool {
        let mut g = self.inner.lock().unwrap();
        let st = g.entry(agent).or_default();
        if st.in_flight {
            return false;
        }
        if !force {
            if st.failed_last && retry_backoff_ms > 0 && now_ms - st.last_attempt_ms < retry_backoff_ms {
                return false;
            }
            if st.value.is_some() && now_ms - st.last_success_ms < ttl_ms {
                return false;
            }
            if st.last_attempt_ms > 0 && now_ms - st.last_attempt_ms < ttl_ms.min(5_000) {
                return false;
            }
        }
        st.in_flight = true;
        st.last_attempt_ms = now_ms;
        true
    }

    pub fn finish(&self, agent: AgentKind, fetched: Option<QuotaInfo>, now_ms: i64) {
        let mut g = self.inner.lock().unwrap();
        let st = g.entry(agent).or_default();
        st.in_flight = false;
        if let Some(mut v) = fetched {
            v.stale = false;
            st.value = Some(v);
            st.last_success_ms = now_ms;
            st.failed_last = false;
        } else {
            st.failed_last = true;
            if let Some(existing) = &mut st.value {
                existing.stale = true;
            }
        }
    }
}

fn collect_jsonl_newest_first(dir: &Path, out: &mut Vec<(PathBuf, SystemTime)>, max_files: usize) {
    if out.len() >= max_files {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            subdirs.push(p);
        } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                out.push((p, m));
            }
        }
    }
    // Codex 会话按 YYYY/MM/DD 分目录，逆序遍历可优先命中最新 rollout 文件，避免被历史文件截断。
    subdirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    for sub in subdirs {
        if out.len() >= max_files {
            break;
        }
        collect_jsonl_newest_first(&sub, out, max_files);
    }
}

pub fn fetch_codex_quota_blocking(home: &Path) -> Option<QuotaInfo> {
    let root = home.join(".codex/sessions");
    if !root.is_dir() {
        return None;
    }
    let mut files = Vec::new();
    collect_jsonl_newest_first(&root, &mut files, 1000);
    files.sort_by_key(|(_, m)| std::cmp::Reverse(*m));
    files.truncate(5);
    for (p, m) in files {
        let m_ms = m
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or_else(|_| unix_ms_now());
        if let Some(text) = read_file_tail_text(&p, TRANSCRIPT_TAIL_BYTES / 2) {
            if let Some(q) = parse_codex_rollout_rate_limits(&text, m_ms) {
                return Some(q);
            }
        }
    }
    None
}

pub fn fetch_claude_quota_blocking(home: &Path, now_ms: i64) -> Option<QuotaInfo> {
    let cred_path = home.join(".claude/.credentials.json");
    let raw = std::fs::read_to_string(&cred_path).ok()?;
    let mut root: Value = serde_json::from_str(&raw).ok()?;
    let oauth = root.get("claudeAiOauth")?.clone();
    let mut access = oauth.get("accessToken")?.as_str()?.trim().to_string();
    if access.is_empty() {
        return None;
    }
    let refresh = oauth
        .get("refreshToken")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let expires_at = oauth.get("expiresAt").and_then(Value::as_i64).unwrap_or(0);
    let plan = oauth
        .get("subscriptionType")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?;

    let mut do_refresh = |client: &reqwest::blocking::Client| -> Option<String> {
        if refresh.is_empty() {
            return None;
        }
        let resp = client
            .post(CLAUDE_TOKEN_URL)
            .header("User-Agent", CLAUDE_UA)
            .json(&serde_json::json!({
                "grant_type": "refresh_token",
                "refresh_token": refresh,
                "client_id": CLAUDE_CLIENT_ID,
            }))
            .send()
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().ok()?;
        let new_acc = body.get("access_token")?.as_str()?.trim().to_string();
        if new_acc.is_empty() {
            return None;
        }
        if let Some(map) = root.get_mut("claudeAiOauth").and_then(Value::as_object_mut) {
            map.insert("accessToken".into(), Value::String(new_acc.clone()));
            if let Some(nr) = body.get("refresh_token").and_then(Value::as_str) {
                if !nr.trim().is_empty() {
                    map.insert("refreshToken".into(), Value::String(nr.trim().to_string()));
                }
            }
            if let Some(ei) = body.get("expires_in").and_then(Value::as_i64) {
                map.insert("expiresAt".into(), Value::Number((now_ms + ei * 1000).into()));
            }
            // 原子 0600 写回（使用进程唯一临时名并 sync，防止多实例并发写入踩踏）
            if let Ok(bytes) = serde_json::to_vec_pretty(&root) {
                let tmp = cred_path.with_extension(format!("json.{}.{}.tmp", std::process::id(), now_ms));
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    if let Ok(mut f) = std::fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .mode(0o600)
                        .open(&tmp)
                    {
                        use std::io::Write;
                        let ok = f.write_all(&bytes).and_then(|_| f.sync_all()).is_ok();
                        drop(f);
                        if ok {
                            if std::fs::rename(&tmp, &cred_path).is_err() {
                                let _ = std::fs::remove_file(&tmp);
                            }
                        } else {
                            let _ = std::fs::remove_file(&tmp);
                        }
                    }
                }
            }
        }
        Some(new_acc)
    };

    if expires_at > 0 && now_ms > expires_at {
        access = do_refresh(&client)?;
    }

    let req_usage = |tok: &str| {
        client
            .get(CLAUDE_USAGE_URL)
            .header("Authorization", format!("Bearer {tok}"))
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("anthropic-version", "2023-06-01")
            .header("User-Agent", CLAUDE_UA)
            .send()
    };

    let mut resp = req_usage(&access).ok()?;
    if resp.status().as_u16() == 401 {
        let new_acc = do_refresh(&client)?;
        resp = req_usage(&new_acc).ok()?;
    }
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().ok()?;
    parse_claude_usage_json(&bytes, &plan, now_ms)
}

pub fn fetch_agy_quota_blocking(active_model: &str, now_ms: i64) -> Option<QuotaInfo> {
    let mut child = std::process::Command::new("agy")
        .args(["usage", "--json"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(12);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let out = child.wait_with_output().ok()?;
                return parse_agy_usage_json(&out.stdout, active_model, now_ms);
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            Err(_) => return None,
        }
    }
}

pub fn fetch_omp_quota_blocking(
    active_provider: &str,
    active_model: &str,
    now_ms: i64,
) -> Option<QuotaInfo> {
    let mut child = std::process::Command::new("omp")
        .args(["usage", "--json"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let out = child.wait_with_output().ok()?;
                return parse_omp_usage_json(&out.stdout, active_provider, active_model, now_ms);
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => return None,
        }
    }
}

pub fn opencode_auth_path(home: &Path) -> PathBuf {
    if let Ok(explicit) = std::env::var("OPENCODE_DATA") {
        let p = explicit.trim();
        if !p.is_empty() {
            return PathBuf::from(p).join("auth.json");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let p = xdg.trim();
        if !p.is_empty() {
            return PathBuf::from(p).join("opencode/auth.json");
        }
    }
    home.join(".local/share/opencode/auth.json")
}

pub fn fetch_opencode_quota_blocking(home: &Path, now_ms: i64) -> Option<QuotaInfo> {
    let auth_path = opencode_auth_path(home);
    let raw = std::fs::read_to_string(auth_path).ok()?;
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    let key = parsed
        .get("opencode-go")
        .and_then(|e| e.get("key"))
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if key.is_empty() {
        return None;
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .ok()?;
    let resp = client
        .get(OPENCODE_USAGE_URL)
        .header("Authorization", format!("Bearer {key}"))
        .header("User-Agent", BROWSER_UA)
        .header("Accept", "application/json")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().ok()?;
    parse_opencode_usage_json(&bytes, now_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_quota_payloads_for_all_providers() {
        let cl = parse_claude_usage_json(
            br#"{"five_hour":{"utilization":45.2,"resets_at":"2026-12-15T15:00:00Z"},"seven_day":{"utilization":28.0}}"#,
            "max",
            1000,
        )
        .unwrap();
        assert_eq!(cl.windows[0].label, "5h");
        assert_eq!(cl.windows[0].used_percent, 45);
        assert_eq!(cl.windows[1].label, "7d");

        let cx = parse_codex_rollout_rate_limits(
            r#"{"timestamp":"2026-12-15T12:00:00Z","payload":{"rate_limits":{"plan_type":"plus","primary":{"window_minutes":300,"used_percent":22.0,"resets_at":1797340000},"secondary":{"window_minutes":10080,"used_percent":41.0,"resets_at":1797800000},"credits":{"unlimited":true}}}}"#,
            1000,
        )
        .unwrap();
        assert_eq!(cx.plan, "plus");
        assert_eq!(cx.windows[0].used_percent, 22);
        assert_eq!(cx.summary, "Unlimited");

        let ag = parse_agy_usage_json(
            br#"{"command":{"data":{"groups":[{"name":"Gemini Pro","buckets":[{"id":"5h","window":"5h","remaining_fraction":0.82,"reset_time":"2026-12-15T16:00:00Z"}]},{"name":"Claude / GPT","buckets":[{"id":"5h","window":"5h","remaining_fraction":0.39}]}]}}}"#,
            "claude-sonnet-4",
            1000,
        )
        .unwrap();
        assert_eq!(ag.windows[0].label, "Claude/GPT 5h");
        assert_eq!(ag.windows[0].used_percent, 61);

        let oc = parse_opencode_usage_json(
            br#"{"usage":{"rolling":{"percent":4.0},"weekly":{"percent":9.0},"monthly":{"percent":12.4}}}"#,
            1000,
        )
        .unwrap();
        assert_eq!(oc.windows[0].label, "30d");
        assert_eq!(oc.windows[0].used_percent, 12);

        // Claude 区分 7d / 7d Opus / 7d Sonnet，且 1.0 不被误放大为 100%
        let cl_multi = parse_claude_usage_json(
            br#"{"five_hour":{"utilization":1.0},"seven_day":{"utilization":30.0},"seven_day_opus":{"utilization":18.0},"seven_day_sonnet":{"utilization":0.42}}"#,
            "max",
            1000,
        )
        .unwrap();
        assert_eq!(cl_multi.windows[0].label, "5h");
        assert_eq!(cl_multi.windows[0].used_percent, 1);
        assert_eq!(cl_multi.windows[1].label, "7d");
        assert_eq!(cl_multi.windows[2].label, "7d Opus");
        assert_eq!(cl_multi.windows[3].label, "7d Sonnet");
        assert_eq!(cl_multi.windows[3].used_percent, 42);

        // AGY 缺失 remaining_fraction 时跳过，避免假报警 100%
        let ag_skip = parse_agy_usage_json(
            br#"{"command":{"data":{"groups":[{"name":"Gemini Pro","buckets":[{"id":"missing","window":"5h"},{"id":"ok","window":"7d","remaining_fraction":0.7}]}]}}}"#,
            "gemini-2.5-pro",
            1000,
        )
        .unwrap();
        assert_eq!(ag_skip.windows.len(), 1);
        assert_eq!(ag_skip.windows[0].label, "Gemini 7d");
        assert_eq!(ag_skip.windows[0].used_percent, 30);

        // Pi (omp) 优先匹配 active_provider
        let omp = parse_omp_usage_json(
            br#"{"reports":[{"provider":"openai-codex","plan":"plus","limits":[{"label":"5h","usedPercent":20.0}]},{"provider":"anthropic","plan":"max","limits":[{"label":"5h","usedPercent":55.0}]}]}"#,
            "anthropic",
            "claude-sonnet-4",
            1000,
        )
        .unwrap();
        assert_eq!(omp.plan, "max");
        assert_eq!(omp.windows[0].label, "anthropic 5h");
        assert_eq!(omp.windows[0].used_percent, 55);

        // 无 omp 时按 Pi provider 关联已有渠道额度
        let mut qmap = HashMap::new();
        qmap.insert(AgentKind::Claude, cl);
        let mapped = map_pi_provider_quota("anthropic", &qmap).unwrap();
        assert_eq!(mapped.provider, AgentKind::Pi);
        assert_eq!(mapped.windows[0].used_percent, 45);
        assert!(mapped.plan.contains("max"));
        assert!(map_pi_provider_quota("local-ollama", &qmap).is_none());
    }

    #[test]
    fn codex_collect_prefers_newest_date_dirs_past_200_files() {
        let root = std::env::temp_dir().join(format!("nlsh-codex-q-{}", unix_ms_now()));
        let old_dir = root.join("2025/01/01");
        let new_dir = root.join("2026/12/24");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::create_dir_all(&new_dir).unwrap();
        for i in 0..220 {
            std::fs::write(old_dir.join(format!("rollout-{i:03}.jsonl")), "").unwrap();
        }
        let newest = new_dir.join("rollout-latest.jsonl");
        std::fs::write(&newest, "{}").unwrap();
        let mut files = Vec::new();
        collect_jsonl_newest_first(&root, &mut files, 1000);
        assert!(files.iter().any(|(p, _)| p == &newest));
        let _ = std::fs::remove_dir_all(&root);
    }
}
