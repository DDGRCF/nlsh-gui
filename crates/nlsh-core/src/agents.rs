//! Startup registry. Only IDs loaded from the user's configuration can name extra programs.
use crate::AgentKind;
use anyhow::{ensure, Result};
use serde::Deserialize;
use std::{collections::HashSet, path::PathBuf, sync::OnceLock};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    pub id: String,
    pub program: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub prompt_flag: Option<String>,
    #[serde(default)]
    pub session_dir: Option<PathBuf>,
    #[serde(default)]
    pub session_flag: Option<String>,
}
pub fn valid_id(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        && s != "shell"
        && crate::PaneId::parse(s).is_none()
}
fn parse(text: &str) -> Result<Vec<Adapter>> {
    let mut entries: Vec<Adapter> = serde_json::from_str(text)?;
    ensure!(entries.len() <= 64, "最多注册 64 个助手");
    let mut names = HashSet::new();
    let mut bins = HashSet::new();
    for e in &mut entries {
        ensure!(valid_id(&e.id), "无效助手 ID");
        for name in std::iter::once(&e.id).chain(&e.aliases) {
            ensure!(
                !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_alphanumeric() || "-_".contains(c))
                    && AgentKind::builtin(name).is_none()
                    && names.insert(name.to_ascii_lowercase()),
                "助手名称或别名冲突 {name}"
            );
        }
        let program = std::path::Path::new(&e.program);
        let bin = program.file_name().and_then(|s| s.to_str()).unwrap_or("");
        ensure!(
            !bin.is_empty()
                && (program.is_absolute() || bin == e.program)
                && AgentKind::builtin(bin).is_none()
                && bins.insert(bin.to_ascii_lowercase()),
            "程序不可与已有助手重名"
        );
        for s in e
            .args
            .iter()
            .chain(e.prompt_flag.iter())
            .chain(e.session_flag.iter())
            .chain(std::iter::once(&e.program))
        {
            ensure!(!s.chars().any(char::is_control), "无效启动参数");
        }
        if let Some(path) = &mut e.session_dir {
            *path = crate::config::expand_tilde(path);
            ensure!(path.is_absolute(), "会话目录须为绝对路径");
        }
    }
    Ok(entries)
}
pub fn registry() -> &'static [Adapter] {
    static REG: OnceLock<Vec<Adapter>> = OnceLock::new();
    REG.get_or_init(|| {
        let path = std::env::var_os("NLSH_AGENTS_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| crate::config::home_dir().join(".config/nlsh-gui/agents.json"));
        if !path.exists() {
            return vec![];
        }
        std::fs::read_to_string(&path)
            .map_err(anyhow::Error::from)
            .and_then(|s| parse(&s))
            .unwrap_or_else(|e| {
                eprintln!("{} 加载失败 {e}", path.display());
                vec![]
            })
    })
}
impl AgentKind {
    pub fn adapter(self) -> Option<&'static Adapter> {
        if let Self::External(id) = self {
            registry().iter().find(|e| e.id == id)
        } else {
            None
        }
    }
}
impl serde::Serialize for AgentKind {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}
impl<'de> Deserialize<'de> for AgentKind {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Self::from_name(&name)
            .filter(|a| a.as_str() == name)
            .ok_or_else(|| serde::de::Error::custom("未注册的助手 ID"))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adapter_validation() {
        assert!(parse(
            r#"[{"id":"nova","program":"nova-cli","aliases":["星云"],"session_dir":"~/sessions"}]"#
        )
        .is_ok());
        for s in [
            r#"[{"id":"pi","program":"new"}]"#,
            r#"[{"id":"nova","program":"../x"}]"#,
            r#"[{"id":"nova","program":"new","aliases":["派"]}]"#,
            r#"[{"id":"nova","program":"new","args":["a\nb"]}]"#,
        ] {
            assert!(parse(s).is_err())
        }
        assert!(serde_json::from_str::<AgentKind>("\"not-registered\"").is_err());
    }
}
