pub mod engine;
pub mod prompt;
pub mod worker;

pub use engine::{InferenceBackend, LocalDualEngine, MockEngine, SummaryOutcome};
pub use prompt::{
    build_env_prefix, build_summarize_prompt, build_turn_input, build_v8_compat_prompt,
};
pub use worker::{BrainHandle, SelfHealedIntent};

mod http;
mod summary;

impl BrainHandle {
    pub fn from_config(cfg: &nlsh_core::AppConfig) -> anyhow::Result<Self> {
        if let Some(port) = cfg.inference_port {
            tracing::info!(port, "使用本地 v10 推理服务");
            let engine = http::HttpEngine::new(port, cfg.max_tokens);
            Ok(Self::spawn(Box::new(engine), false))
        } else if let Some(path) = &cfg.model_path {
            tracing::info!(model = %path.display(), "加载 GGUF 模型");
            Ok(Self::spawn(Box::new(LocalDualEngine::load(cfg)?), false))
        } else {
            Ok(Self::spawn(Box::new(MockEngine::default()), true))
        }
    }
}
