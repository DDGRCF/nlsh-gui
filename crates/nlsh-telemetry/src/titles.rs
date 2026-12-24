//! 只读 Agent 自己提供的标题，永远不从对话正文推断。
use nlsh_core::{native_title, AgentKind};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{path::Path, time::Duration};

pub fn transcript_title(agent: AgentKind, text: &str) -> Option<String> {
    let (kind, key) = match agent {
        AgentKind::Claude => ("custom-title", "customTitle"),
        AgentKind::Pi => ("session_info", "name"),
        _ => return None,
    };
    text.lines().rev().find_map(|line| {
        if !line.contains(kind) {
            return None;
        }
        let row = serde_json::from_str::<Value>(line).ok()?;
        if row.get("type")?.as_str()? != kind {
            return None;
        }
        row.get(key)?.as_str().map(str::to_owned)
    })
}

fn open(path: &Path) -> Option<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    db.busy_timeout(Duration::from_millis(20)).ok()?;
    Some(db)
}

pub fn codex(home: &Path, id: &str) -> Option<String> {
    if id.is_empty() {
        return None;
    }
    let db = open(&home.join(".codex/state_5.sqlite"))?;
    let title: String = db
        .query_row(
            "SELECT coalesce(nullif(trim(name), ''), title) FROM threads WHERE id=?1",
            [id],
            |row| row.get(0),
        )
        .or_else(|_| {
            db.query_row("SELECT title FROM threads WHERE id=?1", [id], |row| {
                row.get(0)
            })
        })
        .ok()?;
    native_title(&title)
}

pub fn opencode(path: &Path, id: &str, cwd: &str) -> Option<String> {
    if id.is_empty() || cwd.is_empty() {
        return None;
    }
    // 进程探测允许回退到最近会话，标题不得跨目录或在多个候选之间猜测。
    let db = open(path)?;
    let title: String = db
        .query_row(
            "SELECT title FROM session WHERE id=?1 AND directory=?2 AND parent_id IS NULL
         AND coalesce(time_archived,0)=0 AND NOT EXISTS (
            SELECT 1 FROM session WHERE directory=?2 AND id<>?1 AND parent_id IS NULL
            AND coalesce(time_archived,0)=0)",
            [id, cwd],
            |row| row.get(0),
        )
        .ok()?;
    native_title(&title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_only_and_latest_wins() {
        let text = r#"{"type":"custom-title","customTitle":"旧名"}
{"type":"message","name":"消息内容"}
{"type":"session_info","name":"Pi 会话"}
{"type":"custom-title","customTitle":"新名"}"#;
        assert_eq!(
            transcript_title(AgentKind::Claude, text).as_deref(),
            Some("新名")
        );
        assert_eq!(
            transcript_title(AgentKind::Pi, text).as_deref(),
            Some("Pi 会话")
        );
        assert_eq!(transcript_title(AgentKind::Codex, text), None);
    }

    #[test]
    fn titles_require_a_matching_session() {
        let home = std::env::temp_dir().join(format!(
            "nlsh-title-{}-{}",
            std::process::id(),
            crate::quota::unix_ms_now()
        ));
        std::fs::create_dir(&home).unwrap();
        let dir = home.join(".codex");
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("state_5.sqlite");
        let db = Connection::open(&file).unwrap();
        db.execute_batch(
            "CREATE TABLE threads(id PRIMARY KEY,name,title);
            INSERT INTO threads VALUES('a','自定名称','原名'),('b',NULL,'会话 B');
            CREATE TABLE session(id PRIMARY KEY,directory,title,parent_id,time_archived);
            INSERT INTO session VALUES('x','/a','会话 X',NULL,NULL);",
        )
        .unwrap();
        assert_eq!(codex(&home, "a").as_deref(), Some("自定名称"));
        assert_eq!(codex(&home, "b").as_deref(), Some("会话 B"));
        assert_eq!(codex(&home, "c"), None);
        assert_eq!(opencode(&file, "x", "/a").as_deref(), Some("会话 X"));
        assert_eq!(opencode(&file, "x", "/b"), None);
        db.execute_batch("INSERT INTO session VALUES('y','/a','会话 Y',NULL,NULL)")
            .unwrap();
        assert_eq!(opencode(&file, "x", "/a"), None);
        drop(db);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
        std::fs::remove_dir(home).unwrap();
    }
}
