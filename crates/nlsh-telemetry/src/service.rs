use crate::activity::infer_activity;
use crate::context::{read_opencode_context, FileTailCache};
use crate::proc_bind::resolve_pane_binding;
use crate::quota::{
    fetch_agy_quota_blocking, fetch_claude_quota_blocking, fetch_codex_quota_blocking,
    fetch_omp_quota_blocking, fetch_opencode_quota_blocking, unix_ms_now, QuotaCache,
};
use nlsh_core::{AgentActivity, AgentKind, ContextUsage, PaneId, QuotaInfo};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{watch, Notify};

#[derive(Debug, Clone)]
pub struct PaneProbeInput {
    pub id: PaneId,
    pub pid: Option<u32>,
    pub cwd: String,
    pub tail_lines: Vec<String>,
    pub command_running: bool,
    pub command_epoch: u64,
    pub last_exit_code: Option<i32>,
}

#[derive(Debug, Clone, Default)]
pub struct PaneTelemetry {
    pub pid: Option<u32>,
    pub title: Option<String>,
    pub agent: AgentKind,
    pub session_id: String,
    pub provider: String,
    pub model_name: String,
    pub thinking: String,
    pub context: ContextUsage,
    pub activity: AgentActivity,
    pub command_epoch: u64,
    pub live_cwd: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TelemetrySnapshot {
    pub panes: HashMap<PaneId, PaneTelemetry>,
    pub quotas: HashMap<AgentKind, QuotaInfo>,
    pub updated_ms: i64,
}

pub struct TelemetryService {
    inputs: Arc<Mutex<Vec<PaneProbeInput>>>,
    rx: watch::Receiver<TelemetrySnapshot>,
    refresh_notify: Arc<Notify>,
    force_quota_flag: Arc<std::sync::atomic::AtomicBool>,
}

impl TelemetryService {
    pub fn spawn(home: PathBuf) -> Self {
        let inputs: Arc<Mutex<Vec<PaneProbeInput>>> = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = watch::channel(TelemetrySnapshot::default());
        let refresh_notify = Arc::new(Notify::new());
        let force_quota_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let inputs_bg = Arc::clone(&inputs);
        let notify_bg = Arc::clone(&refresh_notify);
        let force_bg = Arc::clone(&force_quota_flag);

        tokio::spawn(async move {
            let mut tail_cache = FileTailCache::default();
            let quota_cache = QuotaCache::default();

            loop {
                let snapshot_inputs = inputs_bg.lock().unwrap().clone();
                let force_quota =
                    force_bg.swap(false, std::sync::atomic::Ordering::SeqCst);
                let home_c = home.clone();

                let (next_panes, active_model, next_tail_cache) =
                    tokio::task::spawn_blocking(move || {
                        let mut out_panes = HashMap::new();
                        let mut any_model = String::new();
                        for p in snapshot_inputs {
                            let binding = match p.pid {
                                Some(pid) => resolve_pane_binding(pid, &p.cwd, &home_c),
                                None => Default::default(),
                            };
                            let agent = binding.agent.unwrap_or(AgentKind::Shell);
                            let snap = match agent {
                                AgentKind::OpenCode => binding
                                    .opencode_db_path
                                    .as_deref()
                                    .map(|db| read_opencode_context(db, &binding.session_id))
                                    .unwrap_or_default(),
                                AgentKind::Claude
                                | AgentKind::Codex
                                | AgentKind::Agy
                                | AgentKind::Pi => binding
                                    .transcript_path
                                    .as_deref()
                                    .and_then(|txp| tail_cache.read_cached(agent, txp))
                                    .unwrap_or_default(),
                                AgentKind::External(_) | AgentKind::Shell => Default::default(),
                            };
                            let title = match agent {
                                AgentKind::Codex => crate::titles::codex(&home_c, &binding.session_id),
                                AgentKind::OpenCode => binding.opencode_db_path.as_deref().and_then(|db| {
                                    crate::titles::opencode(db, &binding.session_id, binding.live_cwd.as_deref().unwrap_or(&p.cwd))
                                }),
                                _ => snap.title,
                            };
                            if any_model.is_empty() && !snap.model.is_empty() {
                                any_model = snap.model.clone();
                            }
                            let running = p.command_running || p.pid.is_some_and(crate::proc_bind::foreground_command);
                            let event = snap.activity.filter(|_| {
                                binding.transcript_path.as_ref()
                                    .and_then(|path| path.metadata().ok()?.modified().ok()?.elapsed().ok())
                                    .is_some_and(|age| age < Duration::from_secs(30))
                            });
                            let act = infer_activity(agent, running, p.last_exit_code, &p.tail_lines, event);
                            out_panes.insert(
                                p.id,
                                PaneTelemetry {
                                    pid: p.pid,
                                    title,
                                    agent,
                                    session_id: binding.session_id,
                                    provider: snap.provider,
                                    model_name: snap.model,
                                    thinking: snap.thinking,
                                    context: snap.usage.unwrap_or_default(),
                                    activity: act,
                                    command_epoch: p.command_epoch,
                                    live_cwd: binding.live_cwd,
                                },
                            );
                        }
                        (out_panes, any_model, tail_cache)
                    })
                    .await
                    .unwrap_or_default();
                tail_cache = next_tail_cache;

                let now_ms = unix_ms_now();
                // Codex 为纯本地文件读取，直接快速刷新
                if quota_cache.should_refresh(AgentKind::Codex, 5_000, 5_000, now_ms, force_quota)
                {
                    let h = home.clone();
                    let q = tokio::task::spawn_blocking(move || fetch_codex_quota_blocking(&h))
                        .await
                        .ok()
                        .flatten();
                    quota_cache.finish(AgentKind::Codex, q, unix_ms_now());
                }

                // 慢速网络/子进程 Quota 探测异步脱离主探测周期，完成后立即唤醒推新快照
                let spawn_slow = |agent: AgentKind,
                                  ttl: i64,
                                  backoff: i64,
                                  f: Box<dyn FnOnce() -> Option<QuotaInfo> + Send>| {
                    if quota_cache.should_refresh(agent, ttl, backoff, now_ms, force_quota) {
                        let qc = quota_cache.clone();
                        let n = Arc::clone(&notify_bg);
                        tokio::spawn(async move {
                            let q = tokio::task::spawn_blocking(f).await.ok().flatten();
                            qc.finish(agent, q, unix_ms_now());
                            n.notify_one();
                        });
                    }
                };

                {
                    let h = home.clone();
                    spawn_slow(
                        AgentKind::Claude,
                        60_000,
                        15_000,
                        Box::new(move || fetch_claude_quota_blocking(&h, unix_ms_now())),
                    );
                }
                {
                    let am = active_model.clone();
                    spawn_slow(
                        AgentKind::Agy,
                        60_000,
                        15_000,
                        Box::new(move || fetch_agy_quota_blocking(&am, unix_ms_now())),
                    );
                }
                {
                    let h = home.clone();
                    spawn_slow(
                        AgentKind::OpenCode,
                        60_000,
                        15_000,
                        Box::new(move || fetch_opencode_quota_blocking(&h, unix_ms_now())),
                    );
                }
                {
                    let am = active_model.clone();
                    spawn_slow(
                        AgentKind::Pi,
                        60_000,
                        30_000,
                        Box::new(move || fetch_omp_quota_blocking(&am, unix_ms_now())),
                    );
                }

                let snap = TelemetrySnapshot {
                    panes: next_panes,
                    quotas: quota_cache.peek_all(),
                    updated_ms: unix_ms_now(),
                };
                let _ = tx.send(snap);

                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                    _ = notify_bg.notified() => {}
                }
            }
        });

        Self {
            inputs,
            rx,
            refresh_notify,
            force_quota_flag,
        }
    }

    pub fn update_panes(&self, panes: Vec<PaneProbeInput>) {
        if let Ok(mut g) = self.inputs.lock() {
            *g = panes;
            self.refresh_notify.notify_one();
        }
    }

    pub fn trigger_refresh(&self, force_quota: bool) {
        if force_quota {
            self.force_quota_flag
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        self.refresh_notify.notify_one();
    }

    pub fn latest(&self) -> TelemetrySnapshot {
        self.rx.borrow().clone()
    }
}
