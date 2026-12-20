use crate::engine::{InferenceBackend, SummaryOutcome};
use crate::prompt::{build_summarize_prompt, build_turn_input};
use anyhow::Result;
use nlsh_core::{clean_cmd, AgentKind, EnvSnapshot, ModelIntent, PaneId};
use nlsh_policy::{build_retry_hint, validate, Policy, ToolEntry, Verdict};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use tokio::sync::oneshot;

enum BrainReq {
    Infer {
        env_prefix: String,
        env: EnvSnapshot,
        tools: Vec<ToolEntry>,
        user_input: String,
        retry_hint: Option<String>,
        reply: oneshot::Sender<Result<ModelIntent>>,
    },
    Summarize {
        pane: PaneId,
        prompt: String,
        reply: oneshot::Sender<Result<(PaneId, SummaryOutcome)>>,
    },
    Shutdown,
}

#[derive(Debug, Clone)]
pub struct SelfHealedIntent {
    pub intent: ModelIntent,
    pub verdict: Option<Verdict>,
    pub retried: bool,
}

/// 异步推理客户端：前台推理自动置位 fg_pending 抢占后台 L2 摘要
#[derive(Clone)]
pub struct BrainHandle {
    tx: mpsc::Sender<BrainReq>,
    fg_pending: Arc<AtomicBool>,
    pub is_mock: bool,
    worker: Arc<std::sync::Mutex<Option<std::thread::JoinHandle<()>>>>,
}

impl BrainHandle {
    pub fn spawn(backend: Box<dyn InferenceBackend>, is_mock: bool) -> Self {
        Self::spawn_with(move || Some(backend), is_mock)
    }

    pub fn spawn_with(
        init: impl FnOnce() -> Option<Box<dyn InferenceBackend>> + Send + 'static,
        is_mock: bool,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<BrainReq>();
        let fg_pending = Arc::new(AtomicBool::new(false));
        let fg_bg = Arc::clone(&fg_pending);

        let worker = std::thread::Builder::new()
            .name("nlsh-brain".into())
            .spawn(move || {
                let Some(mut backend) = init() else { return };
                let mut pending_summaries = std::collections::VecDeque::new();
                loop {
                    let req = match rx.recv() {
                        Ok(r) => r,
                        Err(_) => break,
                    };
                    match req {
                        BrainReq::Shutdown => break,
                        BrainReq::Infer {
                            env_prefix,
                            env,
                            tools,
                            user_input,
                            retry_hint,
                            reply,
                        } => {
                            let res = (|| {
                                backend.update_env_prefix(&env_prefix, &env)?;
                                let turn = build_turn_input(
                                    &tools,
                                    &user_input,
                                    retry_hint.as_deref(),
                                );
                                backend.infer_intent(&turn, &tools, &user_input)
                            })();
                            fg_bg.store(false, Ordering::Release);
                            let _ = reply.send(res);
                        }
                        BrainReq::Summarize {
                            pane,
                            prompt,
                            reply,
                        } => {
                            // 若有前台请求排队，则暂缓或让出
                            if fg_bg.load(Ordering::Acquire) {
                                let _ = reply.send(Ok((pane, SummaryOutcome::Preempted)));
                                continue;
                            }
                            let res = backend
                                .summarize_pane(&prompt, &fg_bg)
                                .map(|out| (pane, out));
                            let _ = reply.send(res);
                        }
                    }
                    // 优先排空排队的前台 Infer，再消费待总结项
                    while let Ok(next) = rx.try_recv() {
                        match next {
                            BrainReq::Infer { .. } | BrainReq::Shutdown => {
                                // 处理方式：递归小队列——实际仅在有挤压时重新路由
                                if let BrainReq::Infer {
                                    env_prefix,
                                    env,
                                    tools,
                                    user_input,
                                    retry_hint,
                                    reply,
                                } = next
                                {
                                    let res = (|| {
                                        backend.update_env_prefix(&env_prefix, &env)?;
                                        let turn = build_turn_input(
                                            &tools,
                                            &user_input,
                                            retry_hint.as_deref(),
                                        );
                                        backend.infer_intent(&turn, &tools, &user_input)
                                    })();
                                    fg_bg.store(false, Ordering::Release);
                                    let _ = reply.send(res);
                                } else {
                                    return;
                                }
                            }
                            s @ BrainReq::Summarize { .. } => {
                                pending_summaries.push_back(s);
                            }
                        }
                    }
                    while let Some(BrainReq::Summarize {
                        pane,
                        prompt,
                        reply,
                    }) = pending_summaries.pop_front()
                    {
                        if fg_bg.load(Ordering::Acquire) {
                            let _ = reply.send(Ok((pane, SummaryOutcome::Preempted)));
                            continue;
                        }
                        let res = backend
                            .summarize_pane(&prompt, &fg_bg)
                            .map(|out| (pane, out));
                        let _ = reply.send(res);
                    }
                }
            })
            .expect("spawn nlsh-brain thread");

        Self {
            tx,
            fg_pending,
            is_mock,
            worker: Arc::new(std::sync::Mutex::new(Some(worker))),
        }
    }

    pub fn is_fg_busy(&self) -> bool {
        self.fg_pending.load(Ordering::Acquire)
    }

    pub async fn infer_once(
        &self,
        env_prefix: String,
        env: EnvSnapshot,
        tools: Vec<ToolEntry>,
        user_input: String,
        retry_hint: Option<String>,
    ) -> Result<ModelIntent> {
        self.fg_pending.store(true, Ordering::Release);
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(BrainReq::Infer {
                env_prefix,
                env,
                tools,
                user_input,
                retry_hint,
                reply: reply_tx,
            })
            .map_err(|_| anyhow::anyhow!("推理线程已退出"))?;
        reply_rx.await.map_err(|_| anyhow::anyhow!("推理响应丢失"))?
    }

    /// 完整前台路由 + 有界 1 次自愈闭环
    pub async fn infer_with_self_heal(
        &self,
        env_prefix: String,
        env: EnvSnapshot,
        tools: Vec<ToolEntry>,
        user_input: String,
        policy: &Policy,
        aliases: &HashSet<String>,
    ) -> Result<SelfHealedIntent> {
        let intent = self
            .infer_once(
                env_prefix.clone(),
                env.clone(),
                tools.clone(),
                user_input.clone(),
                None,
            )
            .await?;

        if let ModelIntent::Exec { pane, cmd } = &intent {
            let cleaned = clean_cmd(cmd);
            let v1 = validate(&cleaned, Path::new(&env.cwd), &env.files, policy, aliases);
            if let Verdict::Reject { reason, suggestion } = &v1 {
                let hint = build_retry_hint(reason, suggestion.as_deref());
                let intent2 = self
                    .infer_once(env_prefix, env.clone(), tools, user_input, Some(hint))
                    .await?;
                if let ModelIntent::Exec { pane: p2, cmd: c2 } = &intent2 {
                    let cleaned2 = clean_cmd(c2);
                    let v2 =
                        validate(&cleaned2, Path::new(&env.cwd), &env.files, policy, aliases);
                    return Ok(SelfHealedIntent {
                        intent: ModelIntent::Exec {
                            pane: p2.clone(),
                            cmd: cleaned2,
                        },
                        verdict: Some(v2),
                        retried: true,
                    });
                }
                return Ok(SelfHealedIntent {
                    intent: intent2,
                    verdict: None,
                    retried: true,
                });
            }
            return Ok(SelfHealedIntent {
                intent: ModelIntent::Exec {
                    pane: pane.clone(),
                    cmd: cleaned,
                },
                verdict: Some(v1),
                retried: false,
            });
        }

        Ok(SelfHealedIntent {
            intent,
            verdict: None,
            retried: false,
        })
    }

    pub async fn summarize_pane(
        &self,
        pane: PaneId,
        agent: AgentKind,
        cwd: &str,
        tail: &[String],
    ) -> Result<(PaneId, SummaryOutcome)> {
        let prompt = build_summarize_prompt(agent, cwd, tail);
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(BrainReq::Summarize {
                pane,
                prompt,
                reply: reply_tx,
            })
            .map_err(|_| anyhow::anyhow!("推理线程已退出"))?;
        let (id, result) = reply_rx.await.map_err(|_| anyhow::anyhow!("摘要响应丢失"))??;
        let result = match result {
            SummaryOutcome::Ready(text) => SummaryOutcome::Ready(crate::summary::clean_title(&text)),
            other => other,
        };
        Ok((id, result))
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(BrainReq::Shutdown);
        // Release native model resources before process teardown.
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::MockEngine;
    use std::sync::atomic::AtomicBool;

    #[tokio::test]
    async fn terminal_status_does_not_bypass_summary_inference() {
        let handle = BrainHandle::spawn(Box::new(MockEngine::default()), true);
        let tail = vec!["test result: ok. 3 passed".into(), "error: 新任务失败".into()];
        let (_, result) = handle.summarize_pane(PaneId(1), AgentKind::Shell, ".", &tail).await.unwrap();
        handle.shutdown();
        assert_eq!(result, SummaryOutcome::Ready("排查命令报错输出".into()));
    }

    #[test]
    fn background_summary_preempts_when_fg_pending_is_set() {
        let mut eng = MockEngine {
            summarize_steps: 4,
            ..Default::default()
        };
        let fg = AtomicBool::new(true);
        let out = eng
            .summarize_pane("AGENT:shell PWD:work\nTAIL:\nerror: fail", &fg)
            .unwrap();
        assert_eq!(out, SummaryOutcome::Preempted);

        fg.store(false, Ordering::Release);
        let out2 = eng
            .summarize_pane("AGENT:shell PWD:work\nTAIL:\nerror: fail", &fg)
            .unwrap();
        assert_eq!(out2, SummaryOutcome::Ready("排查命令报错输出".into()));
    }

    #[tokio::test]
    async fn brain_handle_spawn_and_self_heal_flow() {
        let handle = BrainHandle::spawn(Box::new(MockEngine::default()), true);
        let pol = Policy::builtin();
        let aliases = HashSet::new();
        let env = EnvSnapshot {
            cwd: "/tmp".into(),
            files: vec!["Cargo.toml".into()],
            ..Default::default()
        };

        let res_direct = handle
            .infer_with_self_heal(
                "PANES:\np1*(left,idle,shell,—): 新终端\n".into(),
                env.clone(),
                vec![],
                "帮我开个 claude 排查报错".into(),
                &pol,
                &aliases,
            )
            .await
            .unwrap();
        assert!(matches!(
            res_direct.intent,
            ModelIntent::Spawn {
                layout: nlsh_core::SpawnLayout::Current,
                agent: AgentKind::Claude,
                ..
            }
        ));

        let res_split = handle
            .infer_with_self_heal(
                "PANES:\np1*(left,idle,shell,—): 新终端\n".into(),
                env.clone(),
                vec![],
                "在右边开个 claude 帮我排查 auth.rs 报错".into(),
                &pol,
                &aliases,
            )
            .await
            .unwrap();
        assert!(matches!(
            res_split.intent,
            ModelIntent::Spawn {
                layout: nlsh_core::SpawnLayout::Split,
                agent: AgentKind::Claude,
                ..
            }
        ));

        let res_seq = handle
            .infer_with_self_heal(
                "PANES:\np1*(left,idle,shell,—): 新终端\n".into(),
                env.clone(),
                vec![],
                "先把当前面板停靠到左下角，再在右边开个 codex 帮我写测试".into(),
                &pol,
                &aliases,
            )
            .await
            .unwrap();
        assert!(matches!(res_seq.intent, ModelIntent::Seq { ref steps } if steps.len() == 2));

        let (_, sum) = handle
            .summarize_pane(PaneId(1), AgentKind::Shell, "/tmp", &["cargo build ok".into()])
            .await
            .unwrap();
        assert!(matches!(sum, SummaryOutcome::Ready(_)));
        handle.shutdown();
    }
}
