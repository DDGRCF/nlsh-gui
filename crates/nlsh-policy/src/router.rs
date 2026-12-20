use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ToolFile {
    pub meta: Meta,
    #[serde(default)]
    pub subtool: Vec<Subtool>,
    #[serde(default)]
    pub routing: Option<Routing>,
    #[serde(default)]
    pub prompt: Option<PromptSec>,
    #[serde(default)]
    pub security: Option<Security>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Meta {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub binary: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub mode: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Subtool {
    pub id: String,
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default)]
    pub usage: String,
    #[serde(default)]
    pub policy: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Routing {
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default)]
    pub detect_files: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PromptSec {
    #[serde(default)]
    pub usage: String,
    #[serde(default)]
    pub example: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Security {
    #[serde(default)]
    pub default_policy: String,
    #[serde(default)]
    pub whitelist_flags: Vec<String>,
    #[serde(default)]
    pub greylist_flags: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ToolEntry {
    pub id: String,
    pub binary: String,
    pub tier: String,
    pub mode: String,
    pub triggers: Vec<String>,
    pub usage: String,
    pub policy: String,
    pub detect_files: Vec<String>,
    pub whitelist_flags: Vec<String>,
    pub greylist_flags: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Registry {
    pub entries: Vec<ToolEntry>,
    automaton: Option<Arc<AhoCorasick>>,
    pattern_owners: Vec<usize>, // pattern index -> entry index
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("entries_len", &self.entries.len())
            .finish()
    }
}

impl ToolEntry {
    fn from_file(tf: &ToolFile) -> Vec<ToolEntry> {
        let binary = if tf.meta.binary.is_empty() {
            tf.meta.name.clone()
        } else {
            tf.meta.binary.clone()
        };
        let detect = tf
            .routing
            .as_ref()
            .map(|r| r.detect_files.clone())
            .unwrap_or_default();
        if !tf.subtool.is_empty() {
            return tf
                .subtool
                .iter()
                .map(|s| ToolEntry {
                    id: s.id.clone(),
                    binary: binary.clone(),
                    tier: tf.meta.tier.clone(),
                    mode: tf.meta.mode.clone(),
                    triggers: s.triggers.clone(),
                    usage: s.usage.clone(),
                    policy: s.policy.clone(),
                    detect_files: detect.clone(),
                    whitelist_flags: vec![],
                    greylist_flags: vec![],
                })
                .collect();
        }
        let usage = tf.prompt.as_ref().map(|p| p.usage.clone()).unwrap_or_default();
        vec![ToolEntry {
            id: tf.meta.name.clone(),
            binary,
            tier: tf.meta.tier.clone(),
            mode: tf.meta.mode.clone(),
            triggers: tf
                .routing
                .as_ref()
                .map(|r| r.triggers.clone())
                .unwrap_or_default(),
            usage,
            policy: tf
                .security
                .as_ref()
                .map(|s| s.default_policy.clone())
                .unwrap_or_default(),
            detect_files: detect,
            whitelist_flags: tf
                .security
                .as_ref()
                .map(|s| s.whitelist_flags.clone())
                .unwrap_or_default(),
            greylist_flags: tf
                .security
                .as_ref()
                .map(|s| s.greylist_flags.clone())
                .unwrap_or_default(),
        }]
    }
}

impl Registry {
    pub fn from_entries(entries: Vec<ToolEntry>) -> Self {
        let mut patterns = Vec::new();
        let mut pattern_owners = Vec::new();
        for (idx, e) in entries.iter().enumerate() {
            for trig in &e.triggers {
                let low = trig.trim().to_lowercase();
                if !low.is_empty() {
                    patterns.push(low);
                    pattern_owners.push(idx);
                }
            }
        }
        let automaton = if patterns.is_empty() {
            None
        } else {
            AhoCorasickBuilder::new()
                .match_kind(MatchKind::Standard)
                .build(&patterns)
                .ok()
                .map(Arc::new)
        };
        Self {
            entries,
            automaton,
            pattern_owners,
        }
    }

    pub fn load_dir(dir: &Path) -> Self {
        let mut entries = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut paths: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "toml").unwrap_or(false))
                .collect();
            paths.sort();
            for p in paths {
                match std::fs::read_to_string(&p) {
                    Ok(text) => match toml::from_str::<ToolFile>(&text) {
                        Ok(tf) => entries.extend(ToolEntry::from_file(&tf)),
                        Err(e) => tracing::warn!("工具注册文件解析失败 {}: {e}", p.display()),
                    },
                    Err(e) => tracing::warn!("读取工具注册文件失败 {}: {e}", p.display()),
                }
            }
        }
        Self::from_entries(entries)
    }

    pub fn load_for_policy(policy_path: &Path) -> Self {
        let dir = policy_path
            .parent()
            .map(|p| p.join("tools.d"))
            .unwrap_or_else(|| PathBuf::from("config/tools.d"));
        Self::load_dir(&dir)
    }

    /// 多路召回：aho-corasick 触发词(+40) + detect_files(+50) + 拉丁编辑距离(+25) + LRU热惯性(+20)
    pub fn recall(
        &self,
        input: &str,
        files: &[String],
        recent: &[String],
        sniffed: &[ToolEntry],
    ) -> Vec<ToolEntry> {
        let low = input.to_lowercase();
        let toks: Vec<String> = low
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(|t| t.to_string())
            .collect();

        let mut trig_hits: HashSet<usize> = HashSet::new();
        if let Some(ac) = &self.automaton {
            for m in ac.find_iter(&low) {
                if let Some(&owner) = self.pattern_owners.get(m.pattern().as_usize()) {
                    trig_hits.insert(owner);
                }
            }
        }

        let mut scored: Vec<(i32, usize, ToolEntry)> = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            if e.tier == "core" && !e.id.starts_with("agent_") {
                continue;
            }
            let s = score_entry(e, trig_hits.contains(&i), &toks, files, recent);
            if s > 0 {
                scored.push((s, i, e.clone()));
            }
        }
        let base_idx = self.entries.len();
        for (j, e) in sniffed.iter().enumerate() {
            let hit = e
                .triggers
                .iter()
                .any(|t| !t.is_empty() && low.contains(&t.to_lowercase()));
            let s = score_entry(e, hit, &toks, files, recent);
            if s > 0 {
                scored.push((s, base_idx + j, e.clone()));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        scored.into_iter().take(3).map(|(_, _, e)| e).collect()
    }
}

fn score_entry(
    e: &ToolEntry,
    trig_hit: bool,
    toks: &[String],
    files: &[String],
    recent: &[String],
) -> i32 {
    let mut s = 0i32;
    if e.detect_files.iter().any(|f| files.iter().any(|x| x == f)) {
        s += 50;
    }
    if trig_hit {
        s += 40;
    } else {
        'outer: for tok in toks {
            if tok.chars().count() < 4 {
                continue;
            }
            for t in &e.triggers {
                let tl = t.to_lowercase();
                if tl.chars().count() >= 4 && crate::guard::levenshtein(tok, &tl) <= 2 {
                    s += 25;
                    break 'outer;
                }
            }
        }
    }
    if !e.binary.is_empty() && recent.iter().any(|r| r == &e.binary) {
        s += 20;
    }
    s
}

/// 支持 notify 文件监控的热重载注册表
pub struct HotRegistry {
    inner: Arc<RwLock<Registry>>,
    _watcher: Option<RecommendedWatcher>,
}

impl HotRegistry {
    pub fn new(tools_dir: PathBuf) -> Self {
        let initial = Registry::load_dir(&tools_dir);
        let inner = Arc::new(RwLock::new(initial));
        let inner_cb = Arc::clone(&inner);
        let dir_cb = tools_dir.clone();

        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            let Ok(ev) = res else { return };
            let relevant = matches!(
                ev.kind,
                EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
            );
            if !relevant {
                return;
            }
            let touches_toml = ev.paths.iter().any(|p| {
                p.extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x == "toml")
                    .unwrap_or(false)
            });
            if touches_toml {
                let updated = Registry::load_dir(&dir_cb);
                if let Ok(mut g) = inner_cb.write() {
                    *g = updated;
                    tracing::info!("tools.d 热重载完成: {}", dir_cb.display());
                }
            }
        })
        .and_then(|mut w| {
            if tools_dir.exists() {
                w.watch(&tools_dir, RecursiveMode::NonRecursive)?;
            }
            Ok(w)
        })
        .ok();

        Self {
            inner,
            _watcher: watcher,
        }
    }

    pub fn snapshot(&self) -> Registry {
        self.inner.read().map(|g| g.clone()).unwrap_or_default()
    }
}

/// 工作区零配置嗅探: Makefile / package.json / Justfile / Cargo.toml
pub fn sniff_tools(cwd: &Path, files: &[String]) -> Vec<ToolEntry> {
    let mut out: Vec<ToolEntry> = Vec::new();
    let has = |name: &str| files.iter().any(|f| f == name);
    if has("Makefile") || has("makefile") {
        if let Ok(text) = std::fs::read_to_string(cwd.join("Makefile"))
            .or_else(|_| std::fs::read_to_string(cwd.join("makefile")))
        {
            for line in text.lines() {
                if line.starts_with('\t') || line.starts_with(' ') || line.starts_with('#') {
                    continue;
                }
                if let Some(pos) = line.find(':') {
                    let target = line[..pos].trim();
                    if !target.is_empty()
                        && !target.contains(' ')
                        && !target.contains('=')
                        && target
                            .chars()
                            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
                    {
                        out.push(ToolEntry {
                            id: format!("mk_{target}"),
                            binary: "make".into(),
                            tier: "dynamic".into(),
                            mode: "open".into(),
                            triggers: vec![target.to_string()],
                            usage: format!("make {target}"),
                            policy: "greylist".into(),
                            detect_files: vec!["Makefile".into()],
                            ..Default::default()
                        });
                        if out.len() >= 5 {
                            break;
                        }
                    }
                }
            }
        }
    }
    if has("package.json") {
        if let Ok(text) = std::fs::read_to_string(cwd.join("package.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(scripts) = v.get("scripts").and_then(|s| s.as_object()) {
                    for (name, _) in scripts {
                        out.push(ToolEntry {
                            id: format!("npm_{name}"),
                            binary: "npm".into(),
                            tier: "dynamic".into(),
                            mode: "open".into(),
                            triggers: vec![name.clone()],
                            usage: format!("npm run {name}"),
                            policy: "greylist".into(),
                            detect_files: vec!["package.json".into()],
                            ..Default::default()
                        });
                        if out.len() >= 8 {
                            break;
                        }
                    }
                }
            }
        }
    }
    for jf in ["Justfile", "justfile"] {
        if has(jf) {
            if let Ok(text) = std::fs::read_to_string(cwd.join(jf)) {
                for line in text.lines() {
                    if line.starts_with('\t') || line.starts_with(' ') || line.starts_with('#') {
                        continue;
                    }
                    if let Some(pos) = line.find(':') {
                        let name = line[..pos].trim();
                        if !name.is_empty()
                            && !name.contains(' ')
                            && !name.contains('=')
                            && name
                                .chars()
                                .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
                        {
                            out.push(ToolEntry {
                                id: format!("just_{name}"),
                                binary: "just".into(),
                                tier: "dynamic".into(),
                                mode: "open".into(),
                                triggers: vec![name.to_string()],
                                usage: format!("just {name}"),
                                policy: "greylist".into(),
                                detect_files: vec![jf.into()],
                                ..Default::default()
                            });
                            if out.len() >= 8 {
                                break;
                            }
                        }
                    }
                }
            }
            break;
        }
    }
    if has("Cargo.toml") {
        out.push(ToolEntry {
            id: "cargo_ops".into(),
            binary: "cargo".into(),
            tier: "dynamic".into(),
            mode: "open".into(),
            triggers: vec!["cargo".into(), "编译".into(), "rust".into(), "单测".into()],
            usage: "cargo [build|run|test|check|clippy]".into(),
            policy: "greylist".into(),
            detect_files: vec!["Cargo.toml".into()],
            ..Default::default()
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_loads_tools_and_recalls_agents_and_dynamic() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/tools.d");
        let reg = Registry::load_dir(&dir);
        assert!(reg.entries.iter().any(|e| e.id == "agent_codex"));
        assert!(reg.entries.iter().any(|e| e.id == "agent_opencode"));
        assert!(reg
            .entries
            .iter()
            .any(|e| e.id == "mydeploy" && e.mode == "strict"));

        let hits = reg.recall("在右边开个扣德克斯修测试", &["deploy.yaml".into()], &[], &[]);
        assert!(hits.iter().any(|e| e.id == "agent_codex"));
        assert!(hits.iter().any(|e| e.id == "mydeploy"));
    }

    #[test]
    fn sniff_cargo_and_makefile() {
        let dir = std::env::temp_dir().join("nlsh-gui-sniff-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Makefile"), "lint:\n\techo ok\n").unwrap();
        let files = vec!["Makefile".into(), "Cargo.toml".into()];
        let sniffed = sniff_tools(&dir, &files);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(sniffed.iter().any(|t| t.usage == "make lint"));
        assert!(sniffed.iter().any(|t| t.id == "cargo_ops"));
    }
}
