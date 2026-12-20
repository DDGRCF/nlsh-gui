//! Local, read-only handoff references. The GUI never sends the transcript over its control socket.
use crate::AgentProcessBinding;
use anyhow::{bail, ensure, Context, Result};
use nlsh_core::AgentKind;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::File,
    os::unix::fs::{FileExt, MetadataExt},
    path::{Path, PathBuf},
    time::Duration,
};

pub const ENV: &str = "NLSH_HANDOFF";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub agent: AgentKind,
    pub session_id: String,
    path: PathBuf,
    dev: u64,
    ino: u64,
    end: u64,
    database: bool,
}

fn db(path: &Path) -> Result<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(Duration::from_millis(80))?;
    Ok(c)
}

pub fn exact_opencode(path: &Path, cwd: &str, pid: u32) -> Result<String> {
    let cmd = std::fs::read(format!("/proc/{pid}/cmdline"))?;
    let args: Vec<_> = cmd
        .split(|b| *b == 0)
        .filter_map(|s| std::str::from_utf8(s).ok())
        .collect();
    let requested = args
        .windows(2)
        .find(|v| matches!(v[0], "-s" | "--session"))
        .map(|v| v[1])
        .or_else(|| args.iter().find_map(|a| a.strip_prefix("--session=")));
    ensure!(
        !args.contains(&"--fork"),
        "分叉后的 OpenCode 会话请用新 ID 重新打开后交接"
    );
    let conn = db(path)?;
    let mut st=conn.prepare("SELECT id FROM session WHERE directory=?1 AND COALESCE(time_archived,0)=0 AND ((?2 IS NULL AND parent_id IS NULL) OR id=?2) LIMIT 2")?;
    let ids = st
        .query_map((cwd, requested), |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(
        ids.len() == 1,
        "无法唯一确认 OpenCode 会话，请用 --session 明确打开"
    );
    Ok(ids[0].clone())
}

impl Reference {
    pub fn capture(b: &AgentProcessBinding) -> Result<Self> {
        let agent = b.agent.context("请选择 Agent")?;
        let id = &b.session_id;
        ensure!(
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|x| x.is_ascii_alphanumeric() || b"-_".contains(&x)),
            "尚未识别会话 ID，请保存对话后重试"
        );
        let (path, database) = match agent {
            AgentKind::OpenCode => (
                b.opencode_db_path
                    .clone()
                    .context("找不到 OpenCode 数据库")?,
                true,
            ),
            AgentKind::Agy if !b.transcript_path.as_ref().is_some_and(|p| p.is_file()) => (
                nlsh_core::config::home_dir()
                    .join(".gemini/antigravity-cli/conversations")
                    .join(format!("{id}.db")),
                true,
            ),
            AgentKind::Shell => bail!("普通终端没有会话"),
            _ => (
                b.transcript_path.clone().context("没有绑定会话文件")?,
                false,
            ),
        };
        let m = path.metadata().context("会话文件尚未保存")?;
        ensure!(m.is_file() && path.is_absolute(), "无效会话文件");
        let end = if !database {
            m.len()
        } else if agent == AgentKind::Agy {
            db(&path)?.query_row("SELECT coalesce(max(idx)+1,0) FROM steps", [], |r| r.get(0))?
        } else {
            db(&path)?.query_row(
                "SELECT coalesce(max(rowid)+1,0) FROM part WHERE session_id=?1",
                [id],
                |r| r.get(0),
            )?
        };
        ensure!(end > 0, "会话尚无已保存的记录");
        Ok(Self {
            agent,
            session_id: id.clone(),
            path,
            dev: m.dev(),
            ino: m.ino(),
            end,
            database,
        })
    }
    pub fn same_file(&self, other: &Self) -> bool {
        self.agent == other.agent
            && self.session_id == other.session_id
            && self.path == other.path
            && self.ino == other.ino
            && self.dev == other.dev
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    op: String,
    agent: Option<AgentKind>,
    session_id: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
    before: Option<String>,
    #[serde(default)]
    tools: bool,
}

pub fn read(refs: &[Reference], value: Value) -> Result<Value> {
    let req: Request = serde_json::from_value(value)?;
    ensure!(req.op == "session_read", "无效操作");
    let mut matches = refs.iter().filter(|r| {
        req.agent.is_none_or(|agent| agent == r.agent)
            && req.session_id.as_ref().is_none_or(|id| id == &r.session_id)
    });
    let source = matches.next().context("当前交接未包含该会话")?;
    ensure!(req.session_id.is_none() || matches.next().is_none(), "会话 ID 重复，请指定来源 agent");
    let m = source.path.metadata().context("原会话已不可用")?;
    ensure!(
        m.dev() == source.dev
            && m.ino() == source.ino
            && (source.database || m.len() >= source.end),
        "原会话文件已被替换或截断"
    );
    let limit = req.limit.unwrap_or(8);
    let query = req.query.unwrap_or_default().to_lowercase();
    ensure!(
        (1..=50).contains(&limit) && query.len() <= 512,
        "limit 范围为 1–50，搜索词最多 512 字节"
    );
    let (mut pos, mut skip, mut parent) = (source.end, 0usize, String::new());
    let mut previous_codex: Option<(bool, u64)> = None;
    if let Some(cursor) = req.before {
        (pos, skip, parent, previous_codex) =
            serde_json::from_str(&cursor).context("分页游标无效")?;
        ensure!(pos <= source.end && parent.len() < 256, "分页游标越界");
    }
    let mut results = Vec::new();
    let mut budget = 24000;
    let mut next = None;
    // Some Codex releases write both event_msg and response_item for one turn.
    let mut accept = |start: u64, end: u64, v: Value| -> Result<bool> {
        let previous = parent.clone();
        if source.agent == AgentKind::Pi && v.get("parentId").is_some() {
            if !parent.is_empty() && v["id"].as_str() != Some(&parent) {
                return Ok(true);
            }
            parent = v["parentId"].as_str().unwrap_or("-").to_owned();
        }
        let Some((role, body)) = message(source.agent, &v, req.tools) else {
            return Ok(true);
        };
        if source.agent == AgentKind::Codex && role != "tool" {
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            (role, &body).hash(&mut hash);
            let entry = (v["type"] == "event_msg", hash.finish());
            if previous_codex == Some((!entry.0, entry.1)) {
                previous_codex = None;
                return Ok(true);
            }
            previous_codex = Some(entry);
        }
        if body.is_empty() || (!query.is_empty() && !body.to_lowercase().contains(&query)) {
            return Ok(true);
        }
        let mut chars = body.chars().skip(skip);
        let text: String = chars.by_ref().take(budget).collect();
        let used = text.chars().count();
        let more = chars.next().is_some();
        results.push(json!({"role":role,"text":text,"partial":skip!=0||more}));
        budget -= used;
        if more {
            next = Some(serde_json::to_string(&(
                end,
                skip + used,
                previous,
                Option::<(bool, u64)>::None,
            ))?);
            return Ok(false);
        }
        skip = 0;
        if budget == 0 || results.len() >= limit {
            if start > 0 {
                next = Some(serde_json::to_string(&(start, 0, &parent, previous_codex))?);
            }
            return Ok(false);
        }
        Ok(true)
    };
    if source.database {
        let conn = db(&source.path)?;
        if source.agent == AgentKind::OpenCode {
            let mut st=conn.prepare("SELECT p.rowid,json_extract(m.data,'$.role'),p.data FROM part p JOIN message m ON m.id=p.message_id AND m.session_id=p.session_id WHERE p.session_id=?1 AND p.rowid<?2 ORDER BY p.rowid DESC")?;
            let mut rows = st.query((&source.session_id, pos))?;
            while let Some(row) = rows.next()? {
                let id: u64 = row.get(0)?;
                let part: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
                if !accept(
                    id,
                    id + 1,
                    json!({"role":row.get::<_,String>(1)?,"part":part}),
                )? {
                    break;
                }
            }
        } else {
            let mut st=conn.prepare("SELECT idx,step_type,step_payload FROM steps WHERE idx<?1 AND step_type IN (14,15) AND step_format=0 ORDER BY idx DESC")?;
            let mut rows = st.query([pos])?;
            while let Some(row) = rows.next()? {
                let id: u64 = row.get(0)?;
                let user = row.get::<_, i32>(1)? == 14;
                let payload: Vec<u8> = row.get(2)?;
                let fields: &[u64] = if user { &[19, 3, 1] } else { &[20, 1] };
                if let Some(s) = fields
                    .iter()
                    .try_fold(payload.as_slice(), |b, n| field(b, *n))
                    .and_then(|b| std::str::from_utf8(b).ok())
                {
                    if !accept(
                        id,
                        id + 1,
                        json!({"type":if user{"USER_INPUT"}else{"PLANNER_RESPONSE"},"text":s}),
                    )? {
                        break;
                    }
                }
            }
        }
    } else {
        backwards(&File::open(&source.path)?, pos, accept)?;
    }
    results.reverse();
    Ok(
        json!({"agent":source.agent,"session_id":source.session_id,"messages":results,"next_before":next,
        "sources":refs.iter().map(|r|json!({"agent":r.agent,"session_id":r.session_id})).collect::<Vec<_>>()}),
    )
}

// Reverse chunk scan: recent reads do not load the whole log. Cursor offsets are exclusive.
fn backwards(
    file: &File,
    mut pos: u64,
    mut accept: impl FnMut(u64, u64, Value) -> Result<bool>,
) -> Result<()> {
    let mut buf = [0u8; 65536];
    let mut end = pos;
    let mut record = Vec::new();
    while pos > 0 {
        let n = pos.min(buf.len() as u64) as usize;
        pos -= n as u64;
        file.read_exact_at(&mut buf[..n], pos)?;
        for i in (0..n).rev() {
            let offset = pos + i as u64;
            if buf[i] != b'\n' {
                ensure!(record.len() < 32 * 1024 * 1024, "单条会话记录超过 32 MiB");
                record.push(buf[i]);
                if offset != 0 {
                    continue;
                }
            }
            let start = if buf[i] == b'\n' { offset + 1 } else { 0 };
            record.reverse();
            if let Ok(v) = serde_json::from_slice(&record) {
                if !accept(start, end, v)? {
                    return Ok(());
                }
            }
            record.clear();
            end = offset;
        }
    }
    Ok(())
}

// Agy's SQLite steps use protobuf. Only read the visible user and response text fields.
fn field(mut buf: &[u8], want: u64) -> Option<&[u8]> {
    fn varint(b: &mut &[u8]) -> Option<u64> {
        let mut x = 0;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = b.split_first()?;
            *b = rest;
            x |= ((byte & 127) as u64) << shift;
            if byte < 128 {
                return Some(x);
            }
        }
        None
    }
    while !buf.is_empty() {
        let tag = varint(&mut buf)?;
        let len = match tag & 7 {
            0 => {
                varint(&mut buf)?;
                continue;
            }
            1 => 8,
            2 => usize::try_from(varint(&mut buf)?).ok()?,
            5 => 4,
            _ => return None,
        };
        if tag >> 3 == want && tag & 7 == 2 {
            return buf.get(..len);
        }
        buf = buf.get(len..)?;
    }
    None
}

fn message(agent: AgentKind, v: &Value, tools: bool) -> Option<(&'static str, String)> {
    let typ = v["type"].as_str().unwrap_or("");
    let txt = |x: &Value| x.as_str().unwrap_or("").to_owned();
    let role = |x: &Value| match x.as_str()? {
        "user" => Some("user"),
        "assistant" => Some("assistant"),
        _ => None,
    };
    match agent {
        AgentKind::Codex => {
            let p = &v["payload"];
            match (typ, p["type"].as_str()?) {
                ("response_item", "message") => {
                    let who = role(&p["role"])?;
                    let text = p["content"]
                        .as_array()?
                        .iter()
                        .filter(|x| {
                            matches!(x["type"].as_str(), Some("input_text" | "output_text"))
                        })
                        .filter_map(|x| x["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if who == "user"
                        && [
                            "<environment_context>",
                            "<permissions instructions>",
                            "# AGENTS.md instructions",
                            "<turn_aborted>",
                        ]
                        .iter()
                        .any(|prefix| text.starts_with(prefix))
                    {
                        return None;
                    }
                    Some((who, text))
                }
                ("event_msg", "user_message") => Some(("user", txt(&p["message"]))),
                ("event_msg", "agent_message") => Some(("assistant", txt(&p["message"]))),
                ("response_item", "function_call" | "custom_tool_call") if tools => Some((
                    "tool",
                    format!(
                        "{} {} {}",
                        txt(&p["name"]),
                        txt(&p["arguments"]),
                        txt(&p["input"])
                    ),
                )),
                ("response_item", "function_call_output" | "custom_tool_call_output") if tools => {
                    Some(("tool", txt(&p["output"])))
                }
                _ => None,
            }
        }
        AgentKind::Claude | AgentKind::Pi => {
            if !matches!(typ, "message" | "user" | "assistant") || v["isMeta"] == true {
                return None;
            }
            let msg = &v["message"];
            let body = &msg["content"];
            let tool = msg["role"] == "toolResult";
            let mut r = if tool && tools {
                "tool"
            } else {
                role(&msg["role"])?
            };
            let Some(parts) = body.as_array() else {
                return Some((r, txt(body)));
            };
            let mut out = vec![];
            for part in parts {
                match part["type"].as_str()? {
                    "text" => out.push(txt(&part["text"])),
                    "tool_result" if tools => {
                        r = "tool";
                        if let Some(arr) = part["content"].as_array() {
                            out.extend(
                                arr.iter()
                                    .filter(|p| p["type"] == "text")
                                    .map(|p| txt(&p["text"])),
                            )
                        } else {
                            out.push(txt(&part["content"]))
                        }
                    }
                    "toolCall" | "tool_use" if tools => {
                        if out.is_empty() {
                            r = "tool"
                        }
                        out.push(format!(
                            "{} {}",
                            txt(&part["name"]),
                            part.get("arguments").unwrap_or(&part["input"])
                        ));
                    }
                    _ => {}
                }
            }
            Some((r, out.join("\n")))
        }
        AgentKind::External(_) => {
            let msg=v.get("message").filter(|v|v.is_object()).unwrap_or(v);
            let role=if tools && msg["role"]=="tool"{"tool"}else{role(&msg["role"])?};
            let text=msg["text"].as_str().or_else(||msg["content"].as_str())?;
            Some((role,text.into()))
        }
        AgentKind::OpenCode => {
            let p = &v["part"];
            match p["type"].as_str()? {
                "text" if p["synthetic"] != true && p["ignored"] != true => {
                    Some((role(&v["role"])?, txt(&p["text"])))
                }
                "tool" if tools => Some((
                    "tool",
                    format!(
                        "{} {} {}",
                        txt(&p["tool"]),
                        p["state"]["input"],
                        txt(&p["state"]["output"])
                    ),
                )),
                _ => None,
            }
        }
        AgentKind::Agy => {
            if tools && typ == "GENERIC" {
                return Some(("tool", txt(&v["content"])));
            }
            if tools
                && typ == "PLANNER_RESPONSE"
                && v["tool_calls"].is_array()
                && v["content"].is_null()
            {
                return Some(("tool", v["tool_calls"].to_string()));
            }
            let r = match typ {
                "USER_INPUT" | "USER_MESSAGE" => "user",
                "PLANNER_RESPONSE" => "assistant",
                _ => return None,
            };
            ["text", "content", "message", "response"]
                .iter()
                .find_map(|k| v[*k].as_str().map(|s| (r, s.to_owned())))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    struct Log(PathBuf);
    impl Log {
        fn new(name: &str, text: &str) -> Self {
            let path = PathBuf::from(format!("/tmp/nlsh-ref-{}-{name}", std::process::id()));
            File::create_new(&path)
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
            Self(path)
        }
        fn source(&self, agent: AgentKind) -> Reference {
            Reference::capture(&AgentProcessBinding {
                agent: Some(agent),
                session_id: "test-id".into(),
                transcript_path: Some(self.0.clone()),
                opencode_db_path: Some(self.0.clone()),
                ..Default::default()
            })
            .unwrap()
        }
    }
    impl Drop for Log {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    #[test]
    fn codex_visible_responses() {
        let log = Log::new(
            "responses",
            r#"{"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"private"}]}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"task"}]}}
{"type":"event_msg","payload":{"type":"user_message","message":"task"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"done"},{"type":"encrypted_content","text":"secret"}]}}"#,
        );
        let page = read(
            &[log.source(AgentKind::Codex)],
            json!({"op":"session_read"}),
        )
        .unwrap();
        assert_eq!(
            page["messages"],
            json!([{"role":"user","text":"task","partial":false},{"role":"assistant","text":"done","partial":false}])
        );
    }
    #[test]
    fn branch_search_pages_and_snapshot() {
        let log = Log::new(
            "pi",
            r#"{"type":"session","id":"test-id"}
{"type":"message","id":"1","parentId":null,"message":{"role":"user","content":"任务 Hello"}}
{"type":"message","id":"2","parentId":"1","message":{"role":"assistant","content":"other branch"}}
{"type":"message","id":"3","parentId":"1","message":{"role":"assistant","content":[{"type":"thinking","text":"hidden"},{"type":"text","text":"完成"}]}}
{"type":"message","id":"4","parentId":"3","message":{"role":"toolResult","content":"tool log"}}
"#,
        );
        let refs = [log.source(AgentKind::Pi)];
        std::fs::OpenOptions::new()
            .append(true)
            .open(&log.0)
            .unwrap()
            .write_all(br#"{"type":"message","message":{"role":"user","content":"later"}}"#)
            .unwrap();
        let page = read(&refs, json!({"op":"session_read","limit":1})).unwrap();
        assert_eq!(
            page["messages"],
            json!([{"role":"assistant","text":"完成","partial":false}])
        );
        let prev = read(
            &refs,
            json!({"op":"session_read","before":page["next_before"]}),
        )
        .unwrap();
        assert_eq!(prev["messages"][0]["text"], "任务 Hello");
        let history = read(&refs, json!({"op":"session_read","tools":true})).unwrap();
        assert_eq!(history["messages"].as_array().unwrap().len(), 3);
        assert_eq!(history["messages"][2]["role"], "tool");
        let hit = read(&refs, json!({"op":"session_read","query":"HELLO"})).unwrap();
        assert_eq!(hit["messages"], prev["messages"]);
        for request in [
            json!({"op":"session_read","limit":0}),
            json!({"op":"session_read","before":"[999999,0,\"\"]"}),
            json!({"op":"session_read","session_id":"unrelated"}),
            json!({"op":"session_read","path":"/tmp/file"}),
        ] {
            assert!(read(&refs, request).is_err());
        }
        File::create(&log.0).unwrap();
        assert!(read(&refs, json!({"op":"session_read"})).is_err());
    }
    #[test]
    fn long_message_and_multiple_origins() {
        let body = "界".repeat(24002);
        let log = Log::new(
            "codex",
            &json!({"type":"event_msg","payload":{"type":"agent_message","message":body}})
                .to_string(),
        );
        let claude = Log::new(
            "claude",
            r#"{"type":"user","message":{"role":"user","content":"check"}}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"not shared"}]}}"#,
        );
        let mut refs = [
            log.source(AgentKind::Codex),
            claude.source(AgentKind::Claude),
        ];
        assert!(read(&refs, json!({"op":"session_read","session_id":"test-id"})).is_err());
        let page = read(&refs, json!({"op":"session_read","agent":"claude","session_id":"test-id"})).unwrap();
        assert_eq!(page["messages"][0]["text"], "check");
        refs[1].session_id = "older".into();
        let a = read(&refs, json!({"op":"session_read"})).unwrap();
        let b = read(
            &refs,
            json!({"op":"session_read","before":a["next_before"]}),
        )
        .unwrap();
        assert_eq!(
            a["messages"][0]["text"].as_str().unwrap().to_owned()
                + b["messages"][0]["text"].as_str().unwrap(),
            body
        );
        let c = read(&refs, json!({"op":"session_read","session_id":"older"})).unwrap();
        assert_eq!(c["messages"].as_array().unwrap().len(), 1);
        assert_eq!(c["messages"][0]["text"], "check");
    }
    #[test]
    fn opencode_scoped_database() {
        let log = Log::new("opencode", "");
        let c = Connection::open(&log.0).unwrap();
        c.execute_batch(r#"CREATE TABLE session(id,directory,time_archived,parent_id);
CREATE TABLE message(id,session_id,data);
CREATE TABLE part(message_id,session_id,data);
INSERT INTO session VALUES ('test-id','/work',0,NULL),('other','/other',0,NULL);
INSERT INTO message VALUES ('a','test-id','{"role":"assistant"}'),('b','other','{"role":"user"}');
INSERT INTO part VALUES ('a','test-id','{"type":"text","text":"ok"}'),('a','test-id','{"type":"reasoning","text":"hidden"}'),('b','other','{"type":"text","text":"wrong"}');"#).unwrap();
        let pid = std::process::id();
        assert_eq!(exact_opencode(&log.0, "/work", pid).unwrap(), "test-id");
        assert!(exact_opencode(&log.0, "/unknown", pid).is_err());
        c.execute("INSERT INTO session VALUES ('more','/work',0,NULL)", [])
            .unwrap();
        assert!(exact_opencode(&log.0, "/work", pid).is_err());
        let refs = [log.source(AgentKind::OpenCode)];
        let page = read(&refs, json!({"op":"session_read"})).unwrap();
        assert_eq!(
            page["messages"],
            json!([{"role":"assistant","text":"ok","partial":false}])
        );
    }
    #[test]
    fn agy_visible_fields() {
        let log = Log::new(
            "agy",
            r#"{"type":"USER_INPUT","content":"test"}
{"type":"PLANNER_RESPONSE","content":"done","thinking":"private"}"#,
        );
        let page = read(&[log.source(AgentKind::Agy)], json!({"op":"session_read"})).unwrap();
        assert_eq!(page["messages"][1]["text"], "done");
        assert!(!page.to_string().contains("private"));
        assert_eq!(
            field(&[8, 15, 162, 1, 2, 5, 6], 20),
            Some([5, 6].as_slice())
        );
        assert!(field(&[162, 1, 250], 20).is_none());
    }
}
