use crate::prompt::build_v8_compat_prompt;
use anyhow::{bail, Context, Result};
use llama_cpp_2::context::params::{KvCacheType, LlamaContextParams};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::sampling::LlamaSampler;
use nlsh_core::{
    system_prompt_full, AgentKind, AppConfig, Dir, EnvSnapshot, ModelIntent, Region, SpawnLayout,
    SpawnMode, Step, UiOp, panel_grammar, SUMMARIZE_GBNF, SUMMARIZE_SYSTEM_PROMPT,
};
use nlsh_policy::ToolEntry;
use serde::Deserialize;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SummaryOutcome {
    Ready(String),
    Preempted,
}

pub trait InferenceBackend: Send {
    fn update_env_prefix(&mut self, env_prefix: &str, env: &EnvSnapshot) -> Result<()>;
    fn infer_intent(
        &mut self,
        turn_input: &str,
        tools: &[ToolEntry],
        raw_user_input: &str,
    ) -> Result<ModelIntent>;
    fn summarize_pane(
        &mut self,
        prompt: &str,
        fg_pending: &AtomicBool,
    ) -> Result<SummaryOutcome>;
}

const V8_SYSTEM_PROMPT: &str =
    "你是全双工终端路由编译器。根据环境、语音文本和静音时长，仅输出JSON动作(WAIT/ABORT/IGNORE/COMMIT)。\nCORE:\n\
git_inspect: git [status|log -n <n>|diff <file>]\n\
git_write: git [add <file>|commit -m <msg>|checkout <branch>|switch <branch>|push|reset]\n\
docker_ops: docker [ps|images|logs <c>|build .|compose up|exec <c> <cmd>]\n\
tar_ops: tar [czf <out>.tar.gz <dir>|xzf <file>.tar.gz|tf <file>.tar.gz]\n\
rg_ops: rg <pattern> [path]";

const V8_GBNF_GRAMMAR: &str = r#"
root ::= wait | ignore | abort | commit
wait ::= "{\"act\":\"WAIT\"}"
ignore ::= "{\"act\":\"IGNORE\"}"
abort ::= "{\"act\":\"ABORT\"}"
commit ::= "{\"act\":\"COMMIT\",\"cmd\":\"" cmdchars "\"}"
cmdchars ::= char*
char ::= [^"\\\x00-\x1F] | "\\" (["\\/bfnrt] | "u" hex hex hex hex)
hex ::= [0-9a-fA-F]
"#;

#[derive(Deserialize)]
struct V8Action {
    act: String,
    #[serde(default)]
    cmd: Option<String>,
}

fn hash_str(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

pub struct LocalDualEngine {
    // 声明顺序保证 fg_ctx / bg_ctx 先于 model 析构，model 先于 backend 析构
    fg_ctx: LlamaContext<'static>,
    bg_ctx: Option<LlamaContext<'static>>,
    model: Arc<LlamaModel>,
    #[allow(dead_code)]
    backend: LlamaBackend,
    fg_sys_len: i32,
    fg_env_len: i32,
    fg_env_hash: u64,
    bg_sys_len: i32,
    n_ctx: u32,
    bg_n_ctx: u32,
    max_tokens: usize,
    compat_v8: bool,
    last_env: EnvSnapshot,
}

impl LocalDualEngine {
    pub fn load(cfg: &AppConfig) -> Result<Self> {
        Self::initialize(cfg, true)
    }

    /// GUI 只运行面板指令。独立的离线评估工具仍可显式使用双上下文。
    pub fn load_panels(cfg: &AppConfig) -> Result<Self> {
        Self::initialize(cfg, false)
    }

    fn initialize(cfg: &AppConfig, summaries: bool) -> Result<Self> {
        let model_path = cfg
            .model_path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("未配置模型路径"))?;
        let mut backend = LlamaBackend::init().context("初始化 llama.cpp 后端失败")?;
        backend.void_logs();
        let model_params = LlamaModelParams::default().with_n_gpu_layers(cfg.n_gpu_layers);
        let model = Arc::new(
            LlamaModel::load_from_file(&backend, model_path, &model_params)
                .with_context(|| format!("加载模型失败: {}", model_path.display()))?,
        );

        let fg_params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(cfg.n_ctx))
            .with_n_batch(512)
            .with_n_threads(cfg.n_threads)
            .with_n_threads_batch(cfg.n_threads)
            .with_type_k(KvCacheType::Q8_0)
            .with_type_v(KvCacheType::Q8_0);
        // SAFETY: model 存于 Arc 中不移动，且 fg_ctx/bg_ctx 字段在 model 之前声明故优先 drop
        let model_ref: &'static LlamaModel =
            unsafe { std::mem::transmute::<&LlamaModel, &'static LlamaModel>(model.as_ref()) };
        let fg_ctx = model_ref
            .new_context(&backend, fg_params)
            .context("创建前台 LlamaContext 失败")?;
        let bg_ctx = if summaries {
            let bg_params = LlamaContextParams::default()
                .with_n_ctx(NonZeroU32::new(cfg.bg_n_ctx))
                .with_n_batch(512)
                .with_n_threads((cfg.n_threads / 2).max(2))
                .with_n_threads_batch((cfg.n_threads / 2).max(2))
                .with_type_k(KvCacheType::Q8_0)
                .with_type_v(KvCacheType::Q8_0);
            Some(model_ref.new_context(&backend, bg_params)
                .context("创建后台摘要 LlamaContext 失败")?)
        } else {
            None
        };

        let mut engine = Self {
            fg_ctx,
            bg_ctx,
            model,
            backend,
            fg_sys_len: 0,
            fg_env_len: 0,
            fg_env_hash: 0,
            bg_sys_len: 0,
            n_ctx: cfg.n_ctx,
            bg_n_ctx: cfg.bg_n_ctx,
            max_tokens: cfg.max_tokens,
            compat_v8: cfg.compat_v8,
            last_env: EnvSnapshot::default(),
        };
        let _ = LlamaSampler::grammar(&engine.model, panel_grammar(), "root")
            .context("校验 config/semantic.gbnf 失败")?;
        engine.prefill_systems()?;
        Ok(engine)
    }

    fn prefill_systems(&mut self) -> Result<()> {
        let sys = if self.compat_v8 {
            V8_SYSTEM_PROMPT.to_string()
        } else {
            system_prompt_full()
        };
        let fg_prefix = format!("<|im_start|>system\n{sys}<|im_end|>\n<|im_start|>user\n");
        self.fg_sys_len = Self::prefill_ctx(&self.model, &mut self.fg_ctx, self.n_ctx, &fg_prefix)?;
        self.fg_env_len = self.fg_sys_len;

        if let Some(bg) = self.bg_ctx.as_mut() {
            let prefix = format!(
                "<|im_start|>system\n{SUMMARIZE_SYSTEM_PROMPT}<|im_end|>\n<|im_start|>user\n"
            );
            self.bg_sys_len = Self::prefill_ctx(&self.model, bg, self.bg_n_ctx, &prefix)?;
        }
        tracing::info!(
            fg_sys_len = self.fg_sys_len,
            bg_sys_len = self.bg_sys_len,
            compat_v8 = self.compat_v8,
            "KV 前缀预填充完成"
        );
        Ok(())
    }

    fn prefill_ctx(
        model: &LlamaModel,
        ctx: &mut LlamaContext<'_>,
        n_ctx: u32,
        text: &str,
    ) -> Result<i32> {
        let vocab = model.vocab();
        let tokens = vocab.tokenize(text.as_bytes(), true, true);
        if tokens.is_empty() {
            bail!("系统前缀 tokenize 为空");
        }
        if tokens.len() as u32 >= n_ctx {
            bail!("系统前缀过长（{} >= {}）", tokens.len(), n_ctx);
        }
        let mut batch = LlamaBatch::new(tokens.len(), 1);
        let last = tokens.len() as i32 - 1;
        for (i, tok) in tokens.iter().enumerate() {
            let pos = i as i32;
            batch.add(*tok, pos, &[0], pos == last)?;
        }
        ctx.decode(&mut batch).context("系统前缀 decode 失败")?;
        Ok(tokens.len() as i32)
    }

    fn parse_v8_output(raw: &str) -> Result<ModelIntent> {
        let s = raw.find('{').ok_or_else(|| anyhow::anyhow!("v8输出无JSON"))?;
        let e = raw.rfind('}').ok_or_else(|| anyhow::anyhow!("v8输出未闭合"))?;
        let v: V8Action = serde_json::from_str(&raw[s..=e])?;
        match v.act.as_str() {
            "COMMIT" => {
                let cmd = v
                    .cmd
                    .filter(|c| !c.trim().is_empty())
                    .ok_or_else(|| anyhow::anyhow!("v8 COMMIT 缺少 cmd"))?;
                Ok(ModelIntent::Exec {
                    pane: "cur".into(),
                    cmd,
                })
            }
            "ABORT" => Ok(ModelIntent::Abort { pane: "cur".into() }),
            _ => Ok(ModelIntent::Ignore),
        }
    }
}

impl InferenceBackend for LocalDualEngine {
    fn update_env_prefix(&mut self, env_prefix: &str, env: &EnvSnapshot) -> Result<()> {
        self.last_env = env.clone();
        if self.compat_v8 {
            return Ok(());
        }
        let h = hash_str(env_prefix);
        if h == self.fg_env_hash && self.fg_env_len > self.fg_sys_len {
            return Ok(());
        }
        self.fg_ctx
            .kv_cache_seq_rm(0, Some(self.fg_sys_len as u32), None)
            .map_err(|e| anyhow::anyhow!("清理段2 KV 失败: {e:?}"))?;
        self.fg_env_len = self.fg_sys_len;
        if env_prefix.is_empty() {
            self.fg_env_hash = h;
            return Ok(());
        }
        let vocab = self.model.vocab();
        let mut tokens = vocab.tokenize(env_prefix.as_bytes(), false, true);
        let max_env = (self.n_ctx as i32 - self.fg_sys_len - self.max_tokens as i32 - 192).max(16)
            as usize;
        if tokens.len() > max_env {
            tokens.truncate(max_env);
        }
        let mut batch = LlamaBatch::new(tokens.len(), 1);
        let start = self.fg_sys_len;
        let last = tokens.len() as i32 - 1;
        for (i, tok) in tokens.iter().enumerate() {
            let pos = start + i as i32;
            batch.add(*tok, pos, &[0], i as i32 == last)?;
        }
        self.fg_ctx.decode(&mut batch).context("编码段2环境前缀失败")?;
        self.fg_env_len = start + tokens.len() as i32;
        self.fg_env_hash = h;
        Ok(())
    }

    fn infer_intent(
        &mut self,
        turn_input: &str,
        tools: &[ToolEntry],
        raw_user_input: &str,
    ) -> Result<ModelIntent> {
        let base_len = if self.compat_v8 {
            self.fg_sys_len
        } else {
            self.fg_env_len
        };
        let prompt_str = if self.compat_v8 {
            build_v8_compat_prompt(&self.last_env, tools, raw_user_input)
        } else {
            turn_input.to_string()
        };
        let grammar_str = if self.compat_v8 {
            V8_GBNF_GRAMMAR
        } else {
            panel_grammar()
        };

        self.fg_ctx
            .kv_cache_seq_rm(0, Some(base_len as u32), None)
            .map_err(|e| anyhow::anyhow!("清理段3 KV 失败: {e:?}"))?;

        let vocab = self.model.vocab();
        let mut tokens = vocab.tokenize(prompt_str.as_bytes(), false, true);
        if tokens.is_empty() {
            bail!("动态输入 tokenize 为空");
        }
        let reserve = self.max_tokens as i32 + 16;
        let max_dyn = (self.n_ctx as i32 - base_len - reserve).max(1) as usize;
        if tokens.len() > max_dyn {
            let drop = tokens.len() - max_dyn;
            tokens.drain(0..drop);
        }

        let alloc = (tokens.len() + self.max_tokens).max(256);
        let mut batch = LlamaBatch::new(alloc, 1);
        let last_idx = tokens.len() as i32 - 1;
        for (i, tok) in tokens.iter().enumerate() {
            let rel = i as i32;
            batch.add(*tok, base_len + rel, &[0], rel == last_idx)?;
        }
        self.fg_ctx.decode(&mut batch).context("编码段3失败")?;
        let mut n_cur = base_len + tokens.len() as i32;

        let mut sampler = LlamaSampler::chain_simple([
            LlamaSampler::grammar(&self.model, grammar_str, "root")?,
            LlamaSampler::greedy(),
        ]);

        let mut out: Vec<u8> = Vec::new();
        for _ in 0..self.max_tokens {
            let token = sampler.sample(&self.fg_ctx, batch.n_tokens() - 1);
            if self.model.vocab().is_eog(token) {
                break;
            }
            out.extend_from_slice(&self.model.vocab().token_to_piece(token, true, None));
            let text = String::from_utf8_lossy(&out);
            let trimmed = text.trim();
            if self.compat_v8 {
                if Self::parse_v8_output(trimmed).is_ok() {
                    break;
                }
            } else if ModelIntent::parse(trimmed).is_ok() {
                break;
            }
            batch.clear();
            batch.add(token, n_cur, &[0], true)?;
            n_cur += 1;
            self.fg_ctx.decode(&mut batch).context("生成 token 失败")?;
        }
        let raw_text = String::from_utf8_lossy(&out);
        if self.compat_v8 {
            Self::parse_v8_output(&raw_text)
        } else {
            ModelIntent::parse(&raw_text)
        }
    }

    fn summarize_pane(
        &mut self,
        prompt: &str,
        fg_pending: &AtomicBool,
    ) -> Result<SummaryOutcome> {
        if fg_pending.load(Ordering::Acquire) {
            return Ok(SummaryOutcome::Preempted);
        }
        let bg = self.bg_ctx.as_mut().context("未启用摘要推理")?;
        if self.compat_v8 {
            let low = prompt.to_ascii_lowercase();
            let title = if low.contains("error") || prompt.contains("失败") || low.contains("panic") {
                "排查命令报错"
            } else if low.contains("finished") || low.contains("passed") {
                "构建测试完成"
            } else {
                "终端常规会话"
            };
            return Ok(SummaryOutcome::Ready(title.into()));
        }
        bg.kv_cache_seq_rm(0, Some(self.bg_sys_len as u32), None)
            .map_err(|e| anyhow::anyhow!("清理后台 KV 失败: {e:?}"))?;

        let vocab = self.model.vocab();
        let mut tokens = vocab.tokenize(prompt.as_bytes(), false, true);
        if tokens.is_empty() {
            return Ok(SummaryOutcome::Ready(String::new()));
        }
        let max_dyn = (self.bg_n_ctx as i32 - self.bg_sys_len - 32).max(16) as usize;
        if tokens.len() > max_dyn {
            let drop = tokens.len() - max_dyn;
            tokens.drain(0..drop);
        }

        let mut batch = LlamaBatch::new((tokens.len() + 24).max(128), 1);
        let last_idx = tokens.len() as i32 - 1;
        for (i, tok) in tokens.iter().enumerate() {
            batch.add(*tok, self.bg_sys_len + i as i32, &[0], i as i32 == last_idx)?;
        }
        bg.decode(&mut batch).context("解码摘要提示失败")?;
        let mut n_cur = self.bg_sys_len + tokens.len() as i32;

        let mut sampler = LlamaSampler::chain_simple([
            LlamaSampler::grammar(&self.model, SUMMARIZE_GBNF, "root")?,
            LlamaSampler::greedy(),
        ]);

        let mut out = Vec::new();
        for _ in 0..24 {
            if fg_pending.load(Ordering::Acquire) {
                return Ok(SummaryOutcome::Preempted);
            }
            let token = sampler.sample(bg, batch.n_tokens() - 1);
            if self.model.vocab().is_eog(token) {
                break;
            }
            out.extend_from_slice(&self.model.vocab().token_to_piece(token, true, None));
            batch.clear();
            batch.add(token, n_cur, &[0], true)?;
            n_cur += 1;
            bg.decode(&mut batch).context("摘要解码失败")?;
        }
        let title = String::from_utf8_lossy(&out)
            .trim()
            .chars()
            .take(16)
            .collect();
        Ok(SummaryOutcome::Ready(title))
    }
}

/// 无模型规则替身引擎：用于 --no-model 演示、单测与端到端 Smoke Test
#[derive(Default)]
pub struct MockEngine {
    pub last_env_prefix: String,
    pub summarize_steps: usize,
}

impl InferenceBackend for MockEngine {
    fn update_env_prefix(&mut self, env_prefix: &str, _env: &EnvSnapshot) -> Result<()> {
        self.last_env_prefix = env_prefix.to_string();
        Ok(())
    }

    fn infer_intent(
        &mut self,
        _turn_input: &str,
        _tools: &[ToolEntry],
        raw_user_input: &str,
    ) -> Result<ModelIntent> {
        let low = raw_user_input.trim().to_ascii_lowercase();
        if low.is_empty() || low.starts_with("嗯") || low.starts_with("算了") {
            return Ok(ModelIntent::Ignore);
        }
        if low.contains("停掉") || low.contains("停止") || low == "停停停" {
            return Ok(ModelIntent::Abort { pane: "cur".into() });
        }
        // 检测涉及 Agent 与布局的口语三态：直接启动 (Current) / 分屏堆叠 (Split/Stack) / 先调构图再启动 (Seq)
        let detected_agent = if low.contains("claude") || low.contains("克劳德") || low.contains("可劳德") {
            Some(AgentKind::Claude)
        } else if low.contains("codex") || low.contains("扣德克斯") || low.contains("口戴克斯") {
            Some(AgentKind::Codex)
        } else if low.contains("agy")
            || low.contains("antigravity")
            || low.contains("阿吉")
            || low.contains("小蓝")
        {
            Some(AgentKind::Agy)
        } else if low.contains("opencode") || low.contains("开放代码") || low.contains("欧喷扣德") {
            Some(AgentKind::OpenCode)
        } else if low.contains("pi") || low.contains("派") || low.contains("omp") {
            Some(AgentKind::Pi)
        } else {
            None
        };

        let wants_new_pane = low.contains("开一个")
            || low.contains("打开一个")
            || low.contains("新建")
            || low.contains("分屏")
            || low.contains("堆叠")
            || low.contains("标签页")
            || low.contains("新面板")
            || low.contains("新窗口")
            || low.contains("左边")
            || low.contains("右边")
            || low.contains("左侧")
            || low.contains("右侧")
            || low.contains("上面")
            || low.contains("下面")
            || low.contains("上方")
            || low.contains("下方")
            || low.contains("左上")
            || low.contains("右上")
            || low.contains("左下")
            || low.contains("右下")
            || low.contains("旁边");

        let wants_agent_launch = detected_agent.is_some()
            && (low.contains("开")
                || low.contains("启动")
                || low.contains("用")
                || low.contains("叫")
                || low.contains("让")
                || low.contains("拉起")
                || low.contains("进入")
                || low.contains("直接")
                || low.starts_with("codex ")
                || low.starts_with("claude ")
                || low.starts_with("agy ")
                || low.starts_with("pi ")
                || low.starts_with("opencode ")
                || detected_agent.map(|a| low == a.as_str()).unwrap_or(false));

        let pre_ui_step: Option<ModelIntent> = if low.contains("放大") || low.contains("最大化") || low.contains("全屏") {
            Some(ModelIntent::Ui {
                pane: "cur".into(),
                op: UiOp::Zoom,
                target: None,
                region: None,
                dir: None,
                step: None,
            })
        } else if low.contains("还原") {
            Some(ModelIntent::Ui {
                pane: "cur".into(),
                op: UiOp::Unzoom,
                target: None,
                region: None,
                dir: None,
                step: None,
            })
        } else if low.contains("调大") {
            Some(ModelIntent::Ui {
                pane: "cur".into(),
                op: UiOp::Resize,
                target: None,
                region: None,
                dir: Some(Dir::H),
                step: Some(Step::Larger),
            })
        } else if low.contains("调小") {
            Some(ModelIntent::Ui {
                pane: "cur".into(),
                op: UiOp::Resize,
                target: None,
                region: None,
                dir: Some(Dir::H),
                step: Some(Step::Smaller),
            })
        } else if low.contains("交换") {
            Some(ModelIntent::Ui {
                pane: "p1".into(),
                op: UiOp::Swap,
                target: Some("p2".into()),
                region: None,
                dir: None,
                step: None,
            })
        } else if low.contains("关掉") || low.contains("关闭") {
            Some(ModelIntent::Ui {
                pane: "cur".into(),
                op: UiOp::Close,
                target: None,
                region: None,
                dir: None,
                step: None,
            })
        } else if low.contains("停靠") || low.contains("移到") || low.contains("放到") {
            let reg = if low.contains("左下") {
                Region::BottomLeft
            } else if low.contains("右下") {
                Region::BottomRight
            } else if low.contains("左上") {
                Region::TopLeft
            } else if low.contains("右上") {
                Region::TopRight
            } else if low.contains("左") {
                Region::Left
            } else if low.contains("右") {
                Region::Right
            } else {
                Region::Bottom
            };
            Some(ModelIntent::Ui {
                pane: "cur".into(),
                op: UiOp::Dock,
                target: None,
                region: Some(reg),
                dir: None,
                step: None,
            })
        } else {
            None
        };

        let is_compound = low.contains("先")
            || low.contains("然后")
            || low.contains("接着")
            || low.contains("再");

        if let (Some(ui_step), true) = (&pre_ui_step, wants_agent_launch || wants_new_pane) {
            if is_compound {
                let agent = detected_agent.unwrap_or(AgentKind::Shell);
                let spawn_step = build_mock_spawn(agent, &low, wants_new_pane);
                return Ok(ModelIntent::Seq {
                    steps: vec![ui_step.clone(), spawn_step],
                });
            }
        }

        if wants_agent_launch || wants_new_pane {
            let agent = detected_agent.unwrap_or(AgentKind::Shell);
            return Ok(build_mock_spawn(agent, &low, wants_new_pane));
        }

        if let Some(ui_step) = pre_ui_step {
            return Ok(ui_step);
        }
        if low.contains("目录") || low.contains("文件") {
            return Ok(ModelIntent::Exec {
                pane: "cur".into(),
                cmd: "ls -la".into(),
            });
        }
        if low.contains("cargo to ml") || low.contains("config to ml") {
            return Ok(ModelIntent::Exec {
                pane: "cur".into(),
                cmd: "cat Cargo.toml".into(),
            });
        }
        Ok(ModelIntent::Exec {
            pane: "cur".into(),
            cmd: format!("echo {}", nlsh_policy::shell_quote(raw_user_input)),
        })
    }

    fn summarize_pane(
        &mut self,
        prompt: &str,
        fg_pending: &AtomicBool,
    ) -> Result<SummaryOutcome> {
        for _ in 0..self.summarize_steps.max(1) {
            if fg_pending.load(Ordering::Acquire) {
                return Ok(SummaryOutcome::Preempted);
            }
        }
        if prompt.to_ascii_lowercase().contains("error") || prompt.contains("失败") {
            Ok(SummaryOutcome::Ready("排查命令报错输出".into()))
        } else {
            Ok(SummaryOutcome::Ready("终端常规任务运行".into()))
        }
    }
}

fn build_mock_spawn(agent: AgentKind, low: &str, wants_new_pane: bool) -> ModelIntent {
    let explicit_current = low.contains("直接") || low.contains("当前面板") || low.contains("原地");
    let use_stack = low.contains("堆叠") || low.contains("标签页");
    let has_place = low.contains("左")
        || low.contains("右")
        || low.contains("上")
        || low.contains("下")
        || low.contains("旁边")
        || low.contains("分屏")
        || low.contains("新面板")
        || low.contains("新窗口")
        || use_stack
        || wants_new_pane;

    let layout = if agent == AgentKind::Shell {
        if use_stack {
            SpawnLayout::Stack
        } else {
            SpawnLayout::Split
        }
    } else if explicit_current && !has_place {
        SpawnLayout::Current
    } else if use_stack {
        SpawnLayout::Stack
    } else if has_place {
        SpawnLayout::Split
    } else {
        SpawnLayout::Current
    };

    let (dir, region) = if layout == SpawnLayout::Current {
        (None, None)
    } else {
        let reg = if low.contains("左下") {
            Some(Region::BottomLeft)
        } else if low.contains("右下") {
            Some(Region::BottomRight)
        } else if low.contains("左上") {
            Some(Region::TopLeft)
        } else if low.contains("右上") {
            Some(Region::TopRight)
        } else {
            None
        };
        let d = if reg.is_none() {
            if low.contains("左") {
                Some(Dir::Left)
            } else if low.contains("下") {
                Some(Dir::Down)
            } else if low.contains("上") {
                Some(Dir::Up)
            } else {
                Some(Dir::Right)
            }
        } else {
            None
        };
        (d, reg)
    };

    let has_task = low.contains("帮")
        || low.contains("写")
        || low.contains("查")
        || low.contains("修")
        || low.contains("看")
        || low.contains("跑")
        || low.contains("fix");
    let mode = if has_task {
        Some(if low.contains("专门") || low.contains("批处理") {
            SpawnMode::Batch
        } else {
            SpawnMode::Interactive
        })
    } else {
        None
    };
    let task = if has_task {
        Some("{{RAW}}".to_string())
    } else {
        None
    };

    ModelIntent::Spawn {
        layout,
        dir,
        region,
        target: None,
        agent,
        cwd: None,
        mode,
        task,
    }
}
