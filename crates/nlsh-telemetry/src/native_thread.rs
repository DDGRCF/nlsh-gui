//! A dedicated Codex app-server owns the transcript instead of the TUI process.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, Weak},
};
type Session = Mutex<Option<(String, Option<PathBuf>)>>;
static THREADS: LazyLock<Mutex<HashMap<u32, Weak<Session>>>> = LazyLock::new(Default::default);
#[derive(Clone, Default)]
pub struct NativeThread(Arc<Session>);
impl NativeThread {
    pub fn bind(&self, pid: u32) {
        let mut map = THREADS.lock().unwrap();
        map.retain(|_, v| v.strong_count() > 0);
        map.insert(pid, Arc::downgrade(&self.0));
    }
    pub fn update(&self, value: Option<(String, Option<PathBuf>)>) {
        *self.0.lock().unwrap() = value;
    }
    pub(crate) fn lookup(pid: u32) -> Option<(String, Option<PathBuf>)> {
        let thread = THREADS.lock().unwrap().get(&pid)?.upgrade()?;
        let current = thread.lock().unwrap().clone();
        current
    }
}
