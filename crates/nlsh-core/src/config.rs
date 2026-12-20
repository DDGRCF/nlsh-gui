use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize, Default, Clone)]
pub struct FileConfig {
    pub inference_port: Option<u16>,
    pub model_path: Option<PathBuf>,
    pub n_ctx: Option<u32>,
    pub bg_n_ctx: Option<u32>,
    pub n_threads: Option<i32>,
    pub n_gpu_layers: Option<u32>,
    pub shell: Option<String>,
    pub max_tokens: Option<usize>,
    pub policy_path: Option<PathBuf>,
    pub audit_log_path: Option<PathBuf>,
    pub ascii_icons: Option<bool>,
    pub compat_v8: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct LoadOverrides {
    pub config: Option<PathBuf>,
    pub model: Option<PathBuf>,
    pub inference_port: Option<u16>,
    pub no_model: bool,
    pub n_ctx: Option<u32>,
    pub bg_n_ctx: Option<u32>,
    pub n_threads: Option<i32>,
    pub n_gpu_layers: Option<u32>,
    pub shell: Option<String>,
    pub policy: Option<PathBuf>,
    pub audit_log: Option<PathBuf>,
    pub ascii_icons: Option<bool>,
    pub compat_v8: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub inference_port: Option<u16>,
    pub model_path: Option<PathBuf>,
    pub n_ctx: u32,
    pub bg_n_ctx: u32,
    pub n_threads: i32,
    pub n_gpu_layers: u32,
    pub shell: String,
    pub max_tokens: usize,
    pub policy_path: PathBuf,
    pub audit_log_path: PathBuf,
    pub ascii_icons: bool,
    pub compat_v8: bool,
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn expand_tilde(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        home_dir().join(rest)
    } else if s == "~" {
        home_dir()
    } else {
        path.to_path_buf()
    }
}

pub fn default_threads() -> i32 {
    let n = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(6);
    n.clamp(2, 8) as i32
}

fn find_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.exists()).cloned()
}

/// 从当前可执行文件路径向上推导可能的 `nlsh-gui/` 根目录
/// （适配直接运行 `target/{release,debug}/nlsh-gui` 或单测二进制）
fn exe_root_candidates() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let Ok(exe) = std::env::current_exe() else {
        return roots;
    };
    let mut dir = exe.parent().map(Path::to_path_buf);
    for _ in 0..4 {
        let Some(d) = dir else {
            break;
        };
        roots.push(d.clone());
        dir = d.parent().map(Path::to_path_buf);
    }
    roots
}

pub fn resolve_default_policy_path() -> PathBuf {
    let mut candidates = vec![PathBuf::from("./config/policy.toml")];
    for root in exe_root_candidates() {
        candidates.push(root.join("config/policy.toml"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/policy.toml"));
    candidates.push(home_dir().join(".config/nlsh-gui/policy.toml"));
    find_existing(&candidates).unwrap_or_else(|| PathBuf::from("./config/policy.toml"))
}

pub fn resolve_default_model(compat_v8: bool) -> (Option<PathBuf>, bool) {
    // 仅解析指定的原生模型，缺失时保留路径供加载器报告错误。
    const NATIVE_MODELS: &str = include_str!("../../../config/native-models.txt");
    let exe_roots = exe_root_candidates();
    let manifest_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !compat_v8 {
        let name = NATIVE_MODELS.trim();
        let default = PathBuf::from("./models").join(name);
        let mut candidates = vec![default.clone()];
        for root in &exe_roots {
            candidates.push(root.join("models").join(name));
        }
        candidates.push(manifest_root.join("models").join(name));
        return (Some(find_existing(&candidates).unwrap_or(default)), false);
    }
    let mut v8_readonly_candidates =
        vec![PathBuf::from("./../stcmd/models/jev/qwen3-0.6b-jev-v8-q4_k_m.gguf")];
    for root in &exe_roots {
        v8_readonly_candidates.push(root.join("../stcmd/models/jev/qwen3-0.6b-jev-v8-q4_k_m.gguf"));
    }
    v8_readonly_candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../stcmd/models/jev/qwen3-0.6b-jev-v8-q4_k_m.gguf"),
    );
    if let Some(p) = find_existing(&v8_readonly_candidates) {
        return (Some(p), true);
    }
    (None, compat_v8)
}

impl AppConfig {
    pub fn load(ov: &LoadOverrides) -> Result<Self> {
        let cfg_path = ov
            .config
            .clone()
            .unwrap_or_else(|| home_dir().join(".config/nlsh-gui/config.toml"));
        let file: FileConfig = if cfg_path.exists() {
            let text = std::fs::read_to_string(&cfg_path)
                .with_context(|| format!("读取配置文件失败: {}", cfg_path.display()))?;
            toml::from_str(&text)
                .with_context(|| format!("解析配置文件失败: {}", cfg_path.display()))?
        } else {
            FileConfig::default()
        };

        let explicit_compat = ov.compat_v8.or(file.compat_v8).unwrap_or(false);
        let inference_port = if ov.no_model || ov.model.is_some() {
            None
        } else {
            ov.inference_port.or(file.inference_port)
        };
        if inference_port == Some(0) || (inference_port.is_some() && explicit_compat) {
            bail!("推理服务需要非零端口和 v10 协议");
        }
        let (model_path, compat_v8) = if inference_port.is_some() {
            (None, false)
        } else if ov.no_model {
            (None, explicit_compat)
        } else if let Some(m) = ov.model.clone().or(file.model_path.clone()) {
            let m = expand_tilde(&m);
            let auto_v8 = explicit_compat || m.to_string_lossy().contains("jev-v8");
            (Some(m), auto_v8)
        } else {
            resolve_default_model(explicit_compat)
        };

        let n_ctx = ov.n_ctx.or(file.n_ctx).unwrap_or(1024);
        let bg_n_ctx = ov.bg_n_ctx.or(file.bg_n_ctx).unwrap_or(384);
        let max_tokens = file.max_tokens.unwrap_or(192);
        if n_ctx < 512 {
            bail!("n_ctx 过小: {n_ctx}（至少 512）");
        }
        if bg_n_ctx < 256 {
            bail!("bg_n_ctx 过小: {bg_n_ctx}（至少 256）");
        }
        if max_tokens == 0 || max_tokens > 512 {
            bail!("max_tokens 必须在 1..=512: {max_tokens}");
        }

        let policy_path = ov
            .policy
            .clone()
            .or(file.policy_path)
            .map(|p| expand_tilde(&p))
            .unwrap_or_else(resolve_default_policy_path);
        let audit_log_path = ov
            .audit_log
            .clone()
            .or(file.audit_log_path)
            .map(|p| expand_tilde(&p))
            .unwrap_or_else(|| home_dir().join(".local/share/nlsh-gui/audit.log"));

        Ok(Self {
            inference_port,
            model_path,
            n_ctx,
            bg_n_ctx,
            n_threads: ov.n_threads.or(file.n_threads).unwrap_or_else(default_threads),
            n_gpu_layers: ov.n_gpu_layers.or(file.n_gpu_layers).unwrap_or(0),
            shell: ov
                .shell
                .clone()
                .or(file.shell)
                .or_else(|| std::env::var("SHELL").ok())
                .unwrap_or_else(|| "/bin/bash".to_string()),
            max_tokens,
            policy_path,
            audit_log_path,
            ascii_icons: ov.ascii_icons.or(file.ascii_icons).unwrap_or(false),
            compat_v8,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_backend_skips_gguf_and_rejects_invalid_settings() {
        let mut ov = LoadOverrides {
            config: Some(PathBuf::from("/nonexistent-nlsh-gui-cfg.toml")),
            inference_port: Some(1238),
            ..Default::default()
        };
        let cfg = AppConfig::load(&ov).unwrap();
        assert_eq!(cfg.inference_port, Some(1238));
        assert!(cfg.model_path.is_none());
        ov.compat_v8 = Some(true);
        assert!(AppConfig::load(&ov).is_err());
        ov.compat_v8 = None;
        ov.inference_port = Some(0);
        assert!(AppConfig::load(&ov).is_err());
        ov.no_model = true;
        assert!(AppConfig::load(&ov).unwrap().inference_port.is_none());
    }

    #[test]
    fn defaults_isolate_from_stcmd() {
        let cfg = AppConfig::load(&LoadOverrides {
            no_model: true,
            config: Some(PathBuf::from("/nonexistent-nlsh-gui-cfg.toml")),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(cfg.n_ctx, 1024);
        assert_eq!(cfg.bg_n_ctx, 384);
        assert!(cfg.audit_log_path.to_string_lossy().contains("nlsh-gui"));
        assert!(!cfg.audit_log_path.to_string_lossy().contains("nlsh-rs"));
    }

    #[test]
    fn resolve_default_model_prefers_v25_native() {
        let (path, compat_v8) = resolve_default_model(false);
        let p = path.expect("应定位到原生 GGUF 模型");
        assert!(!compat_v8);
        let fname = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let preferred = "qwen3-0.6b-nlsh-v25-q4_k_m.gguf";
        assert_eq!(fname, preferred);
        assert_eq!(include_str!("../../../config/native-models.txt").trim(), preferred);
    }

    #[test]
    fn resolve_default_model_compat_v8_finds_parent_stcmd_model() {
        let v8_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../stcmd/models/jev/qwen3-0.6b-jev-v8-q4_k_m.gguf");
        if v8_path.exists() {
            let (path, compat_v8) = resolve_default_model(true);
            assert!(compat_v8);
            assert!(path.is_some());
        }
    }
}
