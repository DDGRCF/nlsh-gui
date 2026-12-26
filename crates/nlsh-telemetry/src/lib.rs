mod native_thread;
mod titles;
pub mod history;
pub mod context;
pub mod proc_bind;
pub mod quota;
pub mod service;

pub use context::{
    parse_agy_transcript, parse_claude_transcript, parse_codex_transcript, parse_pi_transcript,
    read_opencode_context, FileTailCache, TranscriptSnapshot,
};
pub use proc_bind::{
    bind_opencode_session, collect_descendant_pids, extract_conv_id_from_fd_path,
    resolve_pane_binding, AgentProcessBinding,
};
pub use quota::{
    parse_agy_usage_json, parse_claude_usage_json, parse_codex_rollout_rate_limits,
    map_pi_provider_quota, opencode_auth_path, parse_omp_usage_json, parse_opencode_usage_json,
    QuotaCache,
};
pub use service::{PaneProbeInput, PaneTelemetry, TelemetryService, TelemetrySnapshot};
