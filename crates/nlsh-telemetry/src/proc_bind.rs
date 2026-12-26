pub use crate::native_thread::NativeThread;
use nlsh_core::AgentKind;
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const MAX_DESCENDANTS: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentProcessBinding {
    pub agent: Option<AgentKind>,
    pub agent_pid: Option<u32>,
    pub session_id: String,
    pub transcript_path: Option<PathBuf>,
    pub opencode_db_path: Option<PathBuf>,
    pub live_cwd: Option<String>,
}

/// 读取进程当前的真实工作目录（`/proc/<pid>/cwd` 符号链接）
pub fn read_pid_cwd(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let link = std::fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
    let s = link.to_string_lossy().into_owned();
    if s.is_empty() || s.ends_with(" (deleted)") {
        return None;
    }
    if Path::new(&s).is_dir() {
        Some(s)
    } else {
        None
    }
}

/// 广度优先枚举 root_pid 的后代进程（含自身，上限 max_count）
pub fn collect_descendant_pids(root_pid: u32, max_count: usize) -> Vec<u32> {
    if root_pid == 0 || max_count == 0 {
        return Vec::new();
    }
    let mut seen: BTreeSet<u32> = BTreeSet::from([root_pid]);
    let mut queue: Vec<u32> = vec![root_pid];
    let mut index = 0;
    while index < queue.len() && queue.len() < max_count {
        let pid = queue[index];
        index += 1;
        let task_dir = PathBuf::from(format!("/proc/{pid}/task"));
        let Ok(tasks) = std::fs::read_dir(&task_dir) else {
            continue;
        };
        for task in tasks.flatten() {
            let children_path = task_dir.join(task.file_name()).join("children");
            let Ok(raw) = std::fs::read_to_string(&children_path) else {
                continue;
            };
            for field in raw.split_whitespace() {
                let Ok(child) = field.parse::<u32>() else {
                    continue;
                };
                if child == 0 || seen.contains(&child) {
                    continue;
                }
                seen.insert(child);
                queue.push(child);
                if queue.len() >= max_count {
                    return queue;
                }
            }
        }
    }
    queue
}

pub fn match_agent_bin_name(token: &str) -> Option<AgentKind> {
    let base = Path::new(token)
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| token.to_ascii_lowercase());
    match base.as_str() {
        "claude" => Some(AgentKind::Claude),
        "codex" => Some(AgentKind::Codex),
        "agy" | "antigravity" => Some(AgentKind::Agy),
        "pi" | "omp" => Some(AgentKind::Pi),
        "opencode" => Some(AgentKind::OpenCode),
        _ => nlsh_core::agents::registry().iter().find(|e|Path::new(&e.program).file_name().is_some_and(|n|n.to_string_lossy().eq_ignore_ascii_case(&base))).map(|e|AgentKind::External(&e.id)),
    }
}

/// 识别 /proc/<pid> 是否为五大 Agent 之一（兼容 node/bun 包装的 CLI 脚本）
pub fn detect_agent_for_pid(pid: u32) -> Option<AgentKind> {
    if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
        if let Some(a) = match_agent_bin_name(comm.trim()) {
            return Some(a);
        }
    }
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let mut argv = raw.split(|&b| b == 0);
    let exe = std::str::from_utf8(argv.next()?).ok()?;
    // 不把 vim pi、cat codex 等普通命令的参数误认成 Agent。
    if let Some(agent) = match_agent_bin_name(exe) {
        return Some(agent);
    }
    match file_name(exe) {
        "node" | "nodejs" | "bun" | "deno" => {
            let script = std::str::from_utf8(argv.next()?).ok()?;
            match_agent_bin_name(script).or_else(|| {
                if (script.contains("/pi-coding-agent/")
                    || script.contains("/@mariozechner/pi")
                    || script.contains("/oh-my-pi/"))
                    && script.ends_with(".js")
                {
                    Some(AgentKind::Pi)
                } else {
                    match_agent_bin_name(script.strip_suffix(".js")?)
                }
            })
        }
        _ => None,
    }
}

/// Linux stat 的 comm 可含空格和括号，从最后一个右括号之后取 pgrp、tpgid。
fn process_groups(pid: u32) -> Option<(i32, i32)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    let group = fields.nth(2)?.parse().ok()?;
    let foreground = fields.nth(2)?.parse().ok()?;
    Some((group, foreground))
}

pub fn foreground_command(pid: u32) -> bool {
    process_groups(pid).is_some_and(|(group, fg)| fg > 0 && fg != group)
}

pub fn is_safe_conv_token(id: &str) -> bool {
    if id.is_empty() || id == "." || id == ".." {
        return false;
    }
    !id.contains('/') && !id.contains('\\') && !id.contains(' ')
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

fn extract_underscore_jsonl_id(cleaned: &str, marker: &str) -> Option<String> {
    if cleaned.contains(marker) && cleaned.ends_with(".jsonl") {
        let base = file_name(cleaned);
        let mut stem = base.trim_end_matches(".jsonl").to_owned();
        if let Some(idx) = stem.rfind('_') {
            if idx + 1 < stem.len() {
                stem = stem[idx + 1..].to_owned();
            }
        }
        if is_safe_conv_token(&stem) {
            return Some(stem);
        }
    }
    None
}

/// 从 /proc/<pid>/fd 符号链接目标路径反查会话 ID 与转录文件路径
pub fn extract_conv_id_from_fd_path(
    agent: AgentKind,
    target: &str,
    home: &Path,
) -> Option<(String, Option<PathBuf>)> {
    let cleaned = target
        .trim()
        .trim_end_matches(" (deleted)")
        .replace('\\', "/");
    match agent {
        AgentKind::Agy => {
            if cleaned.contains("/.gemini/antigravity-cli/conversations/") {
                let base = file_name(&cleaned);
                for suffix in [".db-wal", ".db-shm", ".db"] {
                    if let Some(id) = base.strip_suffix(suffix) {
                        if is_safe_conv_token(id) {
                            let tx = home
                                .join(".gemini/antigravity-cli/brain")
                                .join(id)
                                .join(".system_generated/logs/transcript.jsonl");
                            return Some((id.to_owned(), Some(tx)));
                        }
                    }
                }
            }
            if cleaned.contains("/.gemini/antigravity-cli/presence/") && cleaned.ends_with(".lock")
            {
                let base = file_name(&cleaned);
                if let Some(id) = base.strip_suffix(".lock") {
                    if is_safe_conv_token(id) {
                        let tx = home
                            .join(".gemini/antigravity-cli/brain")
                            .join(id)
                            .join(".system_generated/logs/transcript.jsonl");
                        return Some((id.to_owned(), Some(tx)));
                    }
                }
            }
            None
        }
        AgentKind::Pi => extract_underscore_jsonl_id(&cleaned, "/.pi/agent/sessions/")
            .or_else(|| extract_underscore_jsonl_id(&cleaned, "/.omp/agent/sessions/"))
            .or_else(|| extract_underscore_jsonl_id(&cleaned, "/pi/agent/sessions/"))
            .or_else(|| extract_underscore_jsonl_id(&cleaned, "/omp/agent/sessions/"))
            .or_else(|| {
                std::env::var("PI_CODING_AGENT_DIR")
                    .ok()
                    .map(|d| d.trim().trim_end_matches('/').replace('\\', "/"))
                    .filter(|d| !d.is_empty())
                    .and_then(|d| {
                        let marker = format!("{d}/sessions/");
                        extract_underscore_jsonl_id(&cleaned, &marker)
                    })
            })
            .map(|id| (id, Some(PathBuf::from(cleaned)))),
        AgentKind::Claude => {
            if cleaned.contains("/.claude/projects/") && cleaned.ends_with(".jsonl") {
                let stem = file_name(&cleaned).strip_suffix(".jsonl")?;
                if is_safe_conv_token(stem) {
                    return Some((stem.to_owned(), Some(PathBuf::from(cleaned))));
                }
            }
            None
        }
        AgentKind::Codex => {
            if cleaned.contains("/.codex/sessions/") && cleaned.ends_with(".jsonl") {
                let stem = file_name(&cleaned).strip_suffix(".jsonl")?;
                let id = if stem.len() > 36 {
                    let tail = &stem[stem.len() - 36..];
                    if tail.matches('-').count() == 4 && is_safe_conv_token(tail) {
                        tail.to_owned()
                    } else if is_safe_conv_token(stem) {
                        stem.to_owned()
                    } else {
                        return None;
                    }
                } else if is_safe_conv_token(stem) {
                    stem.to_owned()
                } else {
                    return None;
                };
                return Some((id, Some(PathBuf::from(cleaned))));
            }
            None
        }
        AgentKind::External(_) => {
            let path=Path::new(&cleaned);
            let dir=agent.adapter()?.session_dir.as_deref()?;
            if path.parent()!=Some(dir) || path.extension()?.to_str()? != "jsonl"{return None}
            Some((path.file_stem()?.to_str()?.to_owned(),Some(path.to_owned())))
        }
        AgentKind::OpenCode | AgentKind::Shell => None,
    }
}

pub fn opencode_db_path(home: &Path) -> PathBuf {
    if let Ok(explicit) = std::env::var("OPENCODE_DATA") {
        if !explicit.trim().is_empty() {
            return PathBuf::from(explicit.trim()).join("opencode.db");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg.trim()).join("opencode/opencode.db");
        }
    }
    home.join(".local/share/opencode/opencode.db")
}

/// 只读 WAL 模式关联 OpenCode 会话（匹配 directory == pane_cwd 或最近活跃会话）
pub fn bind_opencode_session(db_path: &Path, pane_cwd: &str) -> Option<String> {
    if !db_path.exists() {
        return None;
    }
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(3000));
    let mut stmt = conn
        .prepare(
            "SELECT id, COALESCE(directory, '')
             FROM session
             WHERE COALESCE(time_archived, 0) = 0 AND parent_id IS NULL
             ORDER BY time_updated DESC
             LIMIT 32",
        )
        .ok()?;
    let rows = stmt
        .query_map([], |row| {
            let id: String = row.get(0)?;
            let dir: String = row.get(1)?;
            Ok((id, dir))
        })
        .ok()?;

    let mut fallback: Option<String> = None;
    for r in rows.flatten() {
        if fallback.is_none() {
            fallback = Some(r.0.clone());
        }
        if !pane_cwd.is_empty() && r.1 == pane_cwd {
            return Some(r.0);
        }
    }
    fallback
}

/// 为指定终端面板 PID 解析当前活跃 Agent、真实工作目录与对应会话绑定
pub fn resolve_pane_binding(root_pid: u32, pane_cwd: &str, home: &Path) -> AgentProcessBinding {
    let fg = process_groups(root_pid).map(|(_, fg)| fg).filter(|fg| *fg > 0);
    let mut pids = collect_descendant_pids(root_pid, MAX_DESCENDANTS);
    if let Some(fg) = fg {
        pids.retain(|pid| process_groups(*pid).is_some_and(|(group, _)| group == fg));
    }
    // 只认前台任务，优先外层 Agent，防止其工具或后台作业夺走面板身份。
    let mut agents = pids.iter().filter_map(|&pid| detect_agent_for_pid(pid).map(|a| (pid, a)));
    // node 启动器与实际二进制同名时，转录文件由后者持有。
    let found = agents.next().map(|first| {
        agents.find(|(_, kind)| *kind == first.1).unwrap_or(first)
    });
    let Some((agent_pid, agent)) = found else {
        return AgentProcessBinding {
            live_cwd: read_pid_cwd(root_pid),
            ..Default::default()
        };
    };
    let live_cwd = read_pid_cwd(agent_pid).or_else(|| read_pid_cwd(root_pid));

    if agent == AgentKind::Codex {
        if let Some((session_id, transcript_path)) = NativeThread::lookup(root_pid) {
            return AgentProcessBinding {agent:Some(agent),agent_pid:Some(agent_pid),session_id,transcript_path,live_cwd,..Default::default()};
        }
    }
    if agent == AgentKind::OpenCode {
        let db = opencode_db_path(home);
        let effective_cwd = live_cwd.as_deref().unwrap_or(pane_cwd);
        let sid = bind_opencode_session(&db, effective_cwd).unwrap_or_default();
        return AgentProcessBinding {
            agent: Some(AgentKind::OpenCode),
            agent_pid: Some(agent_pid),
            session_id: sid,
            transcript_path: None,
            opencode_db_path: if db.exists() { Some(db) } else { None },
            live_cwd,
        };
    }

    if let Some(config)=agent.adapter(){
        if let (Some(dir),Some(flag),Ok(cmd))=(&config.session_dir,&config.session_flag,std::fs::read(format!("/proc/{agent_pid}/cmdline"))){
            let args=cmd.split(|c|*c==0).filter_map(|b|std::str::from_utf8(b).ok()).collect::<Vec<_>>();
            if let Some(id)=args.windows(2).find(|v|v[0]==flag).map(|v|v[1]).or_else(||args.iter().find_map(|v|v.strip_prefix(&format!("{flag}=")))) {
                if !id.is_empty() && id.bytes().all(|c|c.is_ascii_alphanumeric()||b"_-".contains(&c)){
                    return AgentProcessBinding{agent:Some(agent),agent_pid:Some(agent_pid),session_id:id.into(),transcript_path:Some(dir.join(format!("{id}.jsonl"))),live_cwd,..Default::default()};
                }
            }
        }
    }
    let mut external = None;
    // 仅使用当前 Agent 持有的会话，避免读取工具或另一个面板的转录。
    if let Ok(entries) = std::fs::read_dir(format!("/proc/{agent_pid}/fd")) {
        for entry in entries.flatten() {
            let Ok(target) = std::fs::read_link(entry.path()) else {
                continue;
            };
            if let Some((sid, tx)) =
                extract_conv_id_from_fd_path(agent, &target.to_string_lossy(), home)
            {
                if agent.adapter().is_some() {
                    if external.as_ref().is_some_and(|(prev,_)|prev!=&sid) {
                        external=None;
                        break;
                    }
                    external=Some((sid,tx));
                    continue;
                }
                return AgentProcessBinding {
                    agent: Some(agent),
                    agent_pid: Some(agent_pid),
                    session_id: sid,
                    transcript_path: tx,
                    opencode_db_path: None,
                    live_cwd,
                };
            }
        }
    }

    let (session_id,transcript_path)=external.unwrap_or_default();
    AgentProcessBinding {
        agent: Some(agent),
        agent_pid: Some(agent_pid),
        session_id,
        transcript_path,
        opencode_db_path: None,
        live_cwd,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_conv_ids_for_all_fd_agents() {
        let home = Path::new("/home/r");
        let claude = extract_conv_id_from_fd_path(
            AgentKind::Claude,
            "/home/r/.claude/projects/-home-r-Scripts/abc-123.jsonl",
            home,
        )
        .unwrap();
        assert_eq!(claude.0, "abc-123");

        let codex = extract_conv_id_from_fd_path(
            AgentKind::Codex,
            "/home/r/.codex/sessions/2026/12/15/rollout-2026-12-15T10-00-00-019b1234-5678-7000-8000-000000000001.jsonl",
            home,
        )
        .unwrap();
        assert_eq!(codex.0, "019b1234-5678-7000-8000-000000000001");

        let agy = extract_conv_id_from_fd_path(
            AgentKind::Agy,
            "/home/r/.gemini/antigravity-cli/conversations/5ef1f529-1ffc.db-wal",
            home,
        )
        .unwrap();
        assert_eq!(agy.0, "5ef1f529-1ffc");
        assert!(agy
            .1
            .unwrap()
            .to_string_lossy()
            .ends_with("brain/5ef1f529-1ffc/.system_generated/logs/transcript.jsonl"));

        let pi = extract_conv_id_from_fd_path(
            AgentKind::Pi,
            "/home/r/.pi/agent/sessions/--proj--/2026-12-12T10-29-26-795Z_01a269cc-ea8a-722b-b55c-9bdabd9a0147.jsonl",
            home,
        )
        .unwrap();
        assert_eq!(pi.0, "01a269cc-ea8a-722b-b55c-9bdabd9a0147");
    }

    #[test]
    fn bind_opencode_sqlite_works() {
        let dir = std::env::temp_dir().join("nlsh-gui-oc-bind-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("opencode.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, title TEXT, time_created INTEGER, time_updated INTEGER, time_archived INTEGER, parent_id TEXT);
             INSERT INTO session VALUES ('ses_old', '/tmp/other', 'a', 1, 10, 0, NULL);
             INSERT INTO session VALUES ('ses_hit', '/home/r/work', 'b', 2, 20, 0, NULL);",
        )
        .unwrap();
        drop(conn);

        assert_eq!(
            bind_opencode_session(&db, "/home/r/work").as_deref(),
            Some("ses_hit")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_pid_cwd_and_resolve_binding_tracks_live_cwd() {
        let pid = std::process::id();
        let expected = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(read_pid_cwd(pid).as_deref(), Some(expected.as_str()));
        assert_eq!(read_pid_cwd(0), None);
        let binding = resolve_pane_binding(pid, "/nonexistent", Path::new("/tmp"));
        assert_eq!(binding.live_cwd.as_deref(), Some(expected.as_str()));
    }
}
