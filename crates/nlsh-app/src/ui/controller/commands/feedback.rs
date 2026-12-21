//! Local-only natural-language dock feedback. Title excerpts require separate opt-in.
use crate::ui::controller::*;
use serde_json::{json, Value};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
    Connection, SqliteConnection,
};
use std::{
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    sync::mpsc,
    thread,
};

fn path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| nlsh_core::config::home_dir().join(".local/state"))
        .join("nlsh-gui/feedback/panels.sqlite3")
}

struct Record {
    at: i64,
    session: String,
    input: String,
    before: Value,
    after: Value,
    route: &'static str,
    prediction: Option<Value>,
    plan: Option<Value>,
    status: &'static str,
}

async fn open(file: &Path) -> Result<SqliteConnection> {
    let dir = file.parent().unwrap();
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(file)?;
    let opts = SqliteConnectOptions::new()
        .filename(file)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(2));
    let mut db = SqliteConnection::connect_with(&opts).await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS panel_feedback (
      id INTEGER PRIMARY KEY, submitted_ms INTEGER NOT NULL, session TEXT NOT NULL,
      input TEXT NOT NULL, before_json TEXT NOT NULL, route TEXT NOT NULL,
      prediction_json TEXT, plan_json TEXT, status TEXT NOT NULL, after_json TEXT NOT NULL
    )",
    )
    .execute(&mut db)
    .await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS title_feedback (
        id INTEGER PRIMARY KEY, accepted_ms INTEGER NOT NULL, session TEXT NOT NULL,
        pane TEXT NOT NULL, agent TEXT NOT NULL, tail_json TEXT NOT NULL,
        generated_title TEXT NOT NULL, route TEXT NOT NULL)",
    )
    .execute(&mut db)
    .await?;
    Ok(db)
}

enum Entry {
    Panel(Record),
    Title {
        session: String,
        pane: String,
        agent: String,
        tail: Vec<String>,
        title: String,
    },
}

#[derive(Default)]
pub(in crate::ui::controller) struct Feedback {
    pending: Option<Record>,
    worker: Option<(mpsc::SyncSender<Entry>, thread::JoinHandle<()>)>,
}
impl Feedback {
    pub(in crate::ui::controller) fn status(&mut self, s: &'static str) {
        if let Some(r) = &mut self.pending {
            r.status = s;
        }
    }
    pub(in crate::ui::controller) fn route(&mut self, s: &'static str) {
        if let Some(r) = &mut self.pending {
            r.route = s;
        }
    }
    pub(in crate::ui::controller) fn prediction(&mut self, intent: &ModelIntent) {
        if let Some(r) = &mut self.pending {
            r.prediction = serde_json::to_value(intent).ok();
        }
    }
    pub(in crate::ui::controller) fn plan(&mut self, steps: &[ModelIntent]) {
        if let Some(r) = &mut self.pending {
            r.plan = serde_json::to_value(steps).ok();
        }
    }
    pub(in crate::ui::controller) fn cancel(&mut self) {
        self.pending = None;
    }
    fn save(&mut self, file: PathBuf, r: Record) {
        self.enqueue(file, Entry::Panel(r));
    }
    pub(in crate::ui::controller) fn title(
        &mut self,
        session: String,
        pane: PaneId,
        agent: AgentKind,
        tail: &[String],
        title: String,
    ) {
        let tail = tail
            .iter()
            .rev()
            .take(15)
            .rev()
            .map(|s| s.chars().take(100).collect())
            .collect();
        self.enqueue(
            path(),
            Entry::Title {
                session,
                pane: pane.to_string(),
                agent: agent.as_str().into(),
                tail,
                title,
            },
        );
    }
    fn enqueue(&mut self, file: PathBuf, r: Entry) {
        if self.worker.is_none() {
            let (tx, rx) = mpsc::sync_channel::<Entry>(2048);
            let handle=thread::Builder::new().name("panel-feedback".into()).spawn(move||{
                let Ok(rt)=tokio::runtime::Builder::new_current_thread().enable_all().build() else {
                    tracing::warn!("反馈线程初始化失败");return
                };
                let mut db=None;
                while let Ok(row)=rx.recv(){
                    let result:Result<()>=rt.block_on(async{
                        if db.is_none(){db=Some(open(&file).await?);}
                        let mut batch=db.as_mut().unwrap().begin().await?;
                        for row in std::iter::once(row).chain(rx.try_iter().take(63)){
                        let row = match row {
                            Entry::Panel(r) => r,
                            Entry::Title {session, pane, agent, tail, title} => {
                                sqlx::query("INSERT INTO title_feedback
                                    (accepted_ms,session,pane,agent,tail_json,generated_title,route)
                                    VALUES (?,?,?,?,?,?,'summary')")
                                    .bind(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as i64)
                                    .bind(session).bind(pane).bind(agent).bind(serde_json::to_string(&tail)?)
                                    .bind(title).execute(&mut *batch).await?;
                                continue;
                            }
                        };
                        sqlx::query("INSERT INTO panel_feedback
                            (submitted_ms,session,input,before_json,route,prediction_json,plan_json,status,after_json)
                            VALUES (?,?,?,?,?,?,?,?,?)")
                            .bind(row.at).bind(row.session).bind(row.input).bind(row.before.to_string())
                            .bind(row.route).bind(row.prediction.map(|v|v.to_string()))
                            .bind(row.plan.map(|v|v.to_string())).bind(row.status).bind(row.after.to_string())
                            .execute(&mut *batch).await?;
                        }
                        batch.commit().await?;
                        Ok(())
                    });
                    if let Err(err)=result{tracing::warn!("本地反馈写入失败 {err}");db=None;}
                }
                if let Some(conn)=db{let _=rt.block_on(conn.close());}
            });
            let Ok(handle) = handle else {
                tracing::warn!("无法创建反馈线程");
                return;
            };
            self.worker = Some((tx, handle));
        }
        if self.worker.as_ref().unwrap().0.try_send(r).is_err() {
            tracing::warn!("本地反馈队列不可用，跳过一条记录");
        }
    }
}
impl Drop for Feedback {
    fn drop(&mut self) {
        if let Some((tx, h)) = self.worker.take() {
            drop(tx);
            let _ = h.join();
        }
    }
}
impl CockpitApp {
    fn feedback_scene(&self) -> Value {
        let snap = self.layout.snapshot();
        let panes: Vec<_> = self
            .layout
            .all_panes()
            .into_iter()
            .filter_map(|id| {
                let rec = self.registry.get(id)?;
                let region = snap
                    .all_rects
                    .get(&id)
                    .map(|r| r.region_label())
                    .unwrap_or("hidden");
                Some(json!({"id":id.to_string(),"is_cur":self.layout.focused==id,
                "agent":rec.agent.as_str(),"activity":rec.activity.label(),"region":region,
                "title":rec.display_title().chars().take(60).collect::<String>(),
                "visible":snap.visible_panes.iter().any(|(p,_)|*p==id)}))
            })
            .collect();
        json!({"project":self.ui.projects.current,"panes":panes,"zoomed":self.layout.zoomed.map(|id|id.to_string()),
            "sidebar":self.ui.sidebar_expanded,"layout":self.layout.root,"floating":self.layout.floating})
    }
    pub(in crate::ui::controller) fn feedback_begin(&mut self, input: &str) {
        if !self.appearance.collect_feedback || self.feedback.pending.is_some() {
            return;
        }
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        self.feedback.pending = Some(Record {
            at,
            session: self.session_name.clone().unwrap_or_default(),
            input: input.to_owned(),
            before: self.feedback_scene(),
            after: Value::Null,
            route: "local",
            prediction: None,
            plan: None,
            status: "routed",
        });
    }
    pub(in crate::ui::controller) fn feedback_finish(&mut self) {
        if self.ui.inferring {
            return;
        }
        if let Some(mut r) = self.feedback.pending.take() {
            r.after = self.feedback_scene();
            if self.ui.inline_banner.is_some() || self.ui.projects.editor.is_some() {
                r.status = "pending_confirmation";
            }
            self.feedback.save(path(), r);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn background_writes_and_flushes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let file = dir.join("feedback.sqlite3");
        let mut f = Feedback::default();
        for i in 0..1400 {
            f.save(
                file.clone(),
                Record {
                    at: i,
                    session: "test".into(),
                    input: "创建 'Codex'".into(),
                    before: json!({}),
                    after: json!({}),
                    route: "qwen",
                    prediction: Some(json!({"act":"IGNORE"})),
                    plan: None,
                    status: "ignored",
                },
            );
        }
        f.title(
            "test".into(),
            PaneId(1),
            AgentKind::Pi,
            &vec!["中".repeat(103); 18],
            "检查字体".into(),
        );
        drop(f);
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async{
            let mut db=open(&file).await.unwrap();
            let n:i64=sqlx::query_scalar("SELECT count(*) FROM panel_feedback WHERE input=? AND status='ignored' AND plan_json IS NULL").bind("创建 'Codex'").fetch_one(&mut db).await.unwrap();
            assert_eq!(n,1400);
            let tail:String=sqlx::query_scalar("SELECT tail_json FROM title_feedback WHERE route='summary' AND generated_title='检查字体'").fetch_one(&mut db).await.unwrap();
            assert_eq!(serde_json::from_str::<Vec<String>>(&tail).unwrap(),vec!["中".repeat(100);15]);
            db.close().await.unwrap();
        });
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
