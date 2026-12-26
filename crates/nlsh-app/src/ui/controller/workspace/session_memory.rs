//! Durable session preferences. Transient input and terminal contents never enter this snapshot.
use crate::ui::controller::*;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{fs, os::unix::fs::OpenOptionsExt};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
struct View {
    recent_runs: Vec<runner::Choice>,
    launches: launcher::LaunchHistory,
    ssh_history: launcher::LaunchHistory,
    remote_projects: std::collections::BTreeMap<String,String>,
    sidebar_collapsed: bool,
    hide_dotfiles: bool,
    run_docked: bool,
    notifications_muted: bool,
    normal_size: Option<[u32; 2]>,
    maximized: bool,
    project: Option<String>,
}

impl View {
    fn remember_size(&mut self, ui: &UiState, maximized: bool) {
        self.maximized = maximized;
        if !maximized {
            let size = [ui.width.round() as u32, ui.height.round() as u32];
            if valid_size(&size) {
                self.normal_size = Some(size);
            }
        }
    }
}

fn valid_size([w, h]: &[u32; 2]) -> bool {
    (360..=16384).contains(w) && (260..=16384).contains(h)
}

#[derive(Default)]
pub(in crate::ui::controller) struct Memory {
    view: View,
    size_changed: bool,
    view_path: Option<PathBuf>,
    projects_path: Option<PathBuf>,
    pending: Option<tokio::task::JoinHandle<()>>,
}

impl Memory {
    pub(in crate::ui::controller) fn window_resized(&mut self) {
        self.size_changed = true;
    }

    pub(in crate::ui::controller) fn maximized(&self) -> bool {
        self.view.maximized
    }

    pub(in crate::ui::controller) fn initial_size(&self, ui: &UiState) -> LogicalSize<f32> {
        match self.view.normal_size.filter(valid_size) {
            Some([w, h]) => LogicalSize::new(w as f32, h as f32),
            None => LogicalSize::new(ui.width, ui.height),
        }
    }

    pub(in crate::ui::controller) async fn flush(&mut self) {
        if let Some(task) = self.pending.take() {
            if let Err(e) = task.await {
                tracing::warn!("保存会话失败 {e}");
            }
        }
    }
}

// A damaged file is read-only for this run. The other file still works.
fn load<T: DeserializeOwned + Default>(path: PathBuf) -> (T, Option<PathBuf>) {
    let data = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::from),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e),
    };
    match data {
        Ok(data) => (data, Some(path)),
        Err(e) => {
            tracing::warn!("读取 {} 失败，保留原文件 {e}", path.display());
            (T::default(), None)
        }
    }
}

fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = file
        .write_all(&bytes)
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    Ok(result?)
}

impl CockpitApp {
    pub(in crate::ui::controller) fn load_session(&mut self, session: &str, resume_project: bool) {
        // The session listener has already validated the name (including Unicode).
        let root = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| nlsh_core::config::home_dir().join(".local/state"))
            .join("nlsh-gui");
        let file = format!("{session}.json");
        (self.projects.cold, self.memory.projects_path) = load(root.join("projects").join(&file));
        (self.memory.view, self.memory.view_path) = load(root.join("views").join(file));
        self.projects.remote.clone_from(&self.memory.view.remote_projects);
        self.ssh_history = self.memory.view.ssh_history.clone();
        self.launches = self.memory.view.launches.clone();
        self.ui.explorer.hide_dotfiles=self.memory.view.hide_dotfiles;
        self.ui.runs.docked=self.memory.view.run_docked;
        self.ui.runs.recent = self.memory.view.recent_runs.clone();
        self.ui.sidebar_expanded = !self.memory.view.sidebar_collapsed;
        self.ui.notices.muted = self.memory.view.notifications_muted;
        if self.memory.projects_path.is_none() || self.memory.view_path.is_none() {
            self.show_toast("部分会话记录读取失败，原文件已保留", 0xDB6D28);
        }
        if resume_project {
            if let Some(name) = self.memory.view.project.clone() {
                if self.projects.cold.contains_key(&name) {
                    match self.switch_to(&name) {
                        Ok(()) => self.show_toast("已恢复工程布局，终端为新会话", 0x58A6FF),
                        Err(e) => self.show_toast(&format!("无法恢复工程 {e}"), 0xDB6D28),
                    }
                }
            }
        }
    }

    pub(in crate::ui::controller) fn checkpoint_view(&mut self) {
        self.checkpoint(false);
    }

    pub(in crate::ui::controller) fn save_projects(&mut self) {
        self.checkpoint(true);
    }

    fn checkpoint(&mut self, force: bool) {
        let Some(rt) = &self.rt else { return };
        let memory = &mut self.memory;
        if memory.view_path.is_none() && memory.projects_path.is_none() {
            return;
        }
        let mut view = memory.view.clone();
        view.remote_projects.clone_from(&self.projects.remote);
        view.ssh_history.clone_from(&self.ssh_history);
        view.launches.clone_from(&self.launches);
        view.hide_dotfiles=self.ui.explorer.hide_dotfiles;
        view.run_docked=self.ui.runs.docked;
        view.recent_runs.clone_from(&self.ui.runs.recent);
        view.sidebar_collapsed = !self.ui.sidebar_expanded;
        view.notifications_muted = self.ui.notices.muted;
        let current = &self.ui.projects.current;
        view.project = (current != projects::DESK).then(|| current.clone());
        // On X11 these state queries involve a round trip. Avoid them on idle ticks.
        let check_window = std::mem::take(&mut memory.size_changed) || force;
        if let Some(w) = self.window.as_ref().filter(|_| check_window) {
            if w.is_minimized() != Some(true) && w.fullscreen().is_none() {
                view.remember_size(&self.ui, w.is_maximized());
            }
        }
        if !force && view == memory.view {
            return;
        }
        let view_path = memory.view_path.clone();
        let projects = memory
            .projects_path
            .clone()
            .filter(|_| force || memory.view.project != view.project)
            .map(|path| (path, self.project_snapshot()))
            .filter(|(_, projects)| !projects.is_empty());
        self.memory.view = view.clone();
        // Preserve ordering even for a rapid detach, reattach and quit.
        let previous = self.memory.pending.take();
        self.memory.pending = Some(rt.spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let result = tokio::task::spawn_blocking(move || {
                if let Some((path, data)) = projects {
                    if let Err(e) = save(&path, &data) {
                        tracing::warn!("保存工程失败 {e}");
                    }
                }
                if let Some(path) = view_path {
                    if let Err(e) = save(&path, &view) {
                        tracing::warn!("保存界面状态失败 {e}");
                    }
                }
            })
            .await;
            if let Err(e) = result {
                tracing::warn!("后台保存会话失败 {e}");
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximized_and_zero_sized_windows_keep_the_normal_size() {
        let mut ui = UiState::default();
        let mut memory = Memory::default();
        memory.view.remember_size(&ui, false);
        let normal = memory.initial_size(&ui);
        ui.width = 2560.;
        ui.height = 1440.;
        memory.view.remember_size(&ui, true);
        assert!(memory.maximized());
        assert_eq!(memory.initial_size(&ui), normal);
        ui.width = 0.;
        ui.height = 0.;
        memory.view.remember_size(&ui, false);
        assert_eq!(memory.initial_size(&ui), normal);
    }

    #[test]
    fn view_round_trip_keeps_private_permissions_and_protects_corrupt_files() {
        use std::os::unix::fs::PermissionsExt;
        let path = PathBuf::from("/tmp").join(format!("nlsh-view-{}.json", uuid::Uuid::new_v4()));
        let view = View {
            sidebar_collapsed: true,
            notifications_muted: true,
            project: Some("开发".into()),
            remote_projects: [("box/work".into(),"远程开发".into()),("box/test".into(),"测试".into())].into(),
            ..Default::default()
        };
        save(&path, &view).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(load::<View>(path.clone()), (view, Some(path.clone())));
        fs::write(&path, "{").unwrap();
        assert_eq!(load::<View>(path.clone()), (View::default(), None));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{");
        fs::remove_file(path).unwrap();
    }
}
