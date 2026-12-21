//! 文件浏览只改变侧栏目录，不向终端或正在工作的 Agent 发送按键。
use crate::ui::sidebar::{DirEntryInfo, ShellSidebarData};
use crate::render::{theme::*, DrawLayer};
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct Explorer {
    pub hide_dotfiles: bool,
    pub active: bool,
    pub expanded: std::collections::HashSet<PathBuf>,
    pub space_down: bool,
    pub marked: std::collections::HashSet<PathBuf>,
    pub dialog: Option<super::file_ops::Dialog>,
    origin: Option<PathBuf>,
    top: std::cell::Cell<usize>,
    pub directory: Option<String>,
    pub query: Option<String>,
    pub selected: Option<PathBuf>,
    pub rows: Vec<usize>,
    pub cursor: usize,
}

impl Explorer {
    pub fn scroll_start(&self, visible: usize, max: usize) -> usize {
        let top = self
            .top
            .get()
            .min(max)
            .min(self.cursor)
            .max((self.cursor + 1).saturating_sub(visible));
        self.top.set(top);
        top
    }
    pub fn space(&mut self) {
        if self.space_down {
            return;
        }
        self.space_down = true;
        if let Some(p) = self.selected.clone() {
            self.toggle_mark(p);
        }
    }
    pub fn extend(&mut self, by: isize, data: &ShellSidebarData) {
        if let Some(p) = self.selected.clone() {
            self.marked.insert(p);
        }
        self.step(by, data);
        if let Some(p) = self.selected.clone() {
            self.marked.insert(p);
        }
    }
    pub fn targets(&self, data: &ShellSidebarData) -> Vec<PathBuf> {
        if self.marked.is_empty() {
            return self.selected.clone().into_iter().collect();
        }
        data.entries
            .iter()
            .filter(|e| self.marked.contains(&e.full_path))
            .map(|e| e.full_path.clone())
            .collect()
    }
    pub fn toggle_mark(&mut self, path: PathBuf) {
        if !self.marked.remove(&path) {
            self.marked.insert(path);
        }
    }
    // l expands in place, then descends only into a visible direct child.
    pub fn expand_or_descend(&mut self, data: &ShellSidebarData) -> bool {
        let Some(row) = self.entry(data).filter(|r| r.is_dir) else {
            return false;
        };
        if self.expanded.insert(row.full_path.clone()) {
            return true;
        }
        if self
            .rows
            .get(self.cursor + 1)
            .is_some_and(|&i| data.entries[i].full_path.parent() == Some(row.full_path.as_path()))
        {
            self.step(1, data);
        }
        false
    }
    pub fn toggle_branch(&mut self, path: PathBuf) {
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
    }
    pub fn open(&mut self, data: &ShellSidebarData, start: usize) {
        if !self.active && !data.cwd.is_empty() {
            self.origin = Some(data.cwd.clone().into());
        }
        self.active = true;
        self.top.set(start);
        self.cursor = start;
        self.refresh(data);
    }
    pub fn close(&mut self) {
        self.active = false;
        self.space_down = false;
        self.marked.clear();
        self.dialog = None;
        self.query = None;
        self.directory = None;
        self.origin = None;
        self.rows.clear();
    }
    pub fn return_to_origin(&mut self, current: &str) -> bool {
        let Some(origin) = self.origin.as_ref() else {
            return false;
        };
        if origin == std::path::Path::new(current) {
            return false;
        }
        self.browse(origin.clone(), current);
        true
    }
    pub fn browse(&mut self, path: PathBuf, current: &str) {
        if self.origin.is_none() && !current.is_empty() {
            self.origin = Some(current.into());
        }
        self.selected = if std::path::Path::new(current).parent() == Some(path.as_path()) {
            Some(current.into())
        } else {
            None
        };
        self.space_down = false;
        self.marked.clear();
        self.top.set(0);
        self.directory = Some(path.to_string_lossy().into_owned());
        self.query = None;
        self.cursor = 0;
        self.rows.clear();
    }
    pub fn refresh(&mut self, data: &ShellSidebarData) {
        if !self.active {
            return;
        }
        if !self.marked.is_empty() {
            let paths: std::collections::HashSet<_> =
                data.entries.iter().map(|e| &e.full_path).collect();
            self.marked.retain(|p| paths.contains(p));
        }
        self.rows.clear();
        let query = self.query.as_deref().unwrap_or("").to_lowercase();
        for (i, e) in data.entries.iter().enumerate() {
            if query.is_empty() || {
                let name = e.name.to_lowercase();
                let mut chars = name.chars();
                query.chars().all(|q| chars.any(|c| c == q))
            } {
                self.rows.push(i);
            }
        }
        self.cursor = self
            .rows
            .iter()
            .position(|&i| Some(&data.entries[i].full_path) == self.selected.as_ref())
            .unwrap_or(self.cursor);
        self.step(0, data);
    }
    pub fn step(&mut self, offset: isize, data: &ShellSidebarData) {
        self.cursor = self
            .cursor
            .saturating_add_signed(offset)
            .min(self.rows.len().saturating_sub(1));
        self.selected = self.entry(data).map(|entry| entry.full_path.clone());
    }
    pub fn entry<'a>(&self, data: &'a ShellSidebarData) -> Option<&'a DirEntryInfo> {
        data.entries.get(*self.rows.get(self.cursor)?)
    }
    pub fn search(&mut self, text: &str, data: &ShellSidebarData) {
        self.query.get_or_insert_with(String::new).push_str(text);
        self.cursor = 0;
        self.refresh(data);
    }
}

pub fn draw_row(layer: &mut DrawLayer, r: [f32; 4], selected: bool, focused: bool, hover: bool) {
    let [x, y, w, h] = r;
    if selected {
        layer.push_rounded_rect(
            x,
            y,
            w,
            h,
            5.,
            rgba_hex(ACCENT_PRIMARY, if focused { 0.095 } else { 0.035 }),
            0.,
            [0.; 4],
        );
        layer.push_rounded_rect(
            x + 1.,
            y + 4.,
            2.,
            h - 8.,
            1.,
            rgba_hex(ACCENT_PRIMARY, if focused { 0.62 } else { 0.24 }),
            0.,
            [0.; 4],
        );
    } else if hover {
        layer.push_rounded_rect(x, y, w, h, 5., rgba_hex(BG_HOVER, 0.26), 0., [0.; 4]);
    }
}

/// Use desktop MIME associations. Never interpolate a filename into a shell.
pub(in crate::ui) fn open_default(path: &std::path::Path) -> anyhow::Result<()> {
    use std::process::{Command, Stdio};
    let path = std::path::absolute(path)?;
    anyhow::ensure!(path.is_file(), "文件不存在或不是普通文件");
    for program in ["xdg-open", "gio"] {
        let mut cmd = Command::new(program);
        if program == "gio" {
            cmd.arg("open");
        }
        match cmd
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) if status.success() => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
            Ok(_) => anyhow::bail!("请检查该文件类型的默认应用"),
        }
    }
    anyhow::bail!("系统未安装 xdg-open 或 gio")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn files(names: &[&str]) -> ShellSidebarData {
        let entries = names
            .iter()
            .map(|name| DirEntryInfo {
                name: name.to_string(),
                icon: crate::ui::sidebar::file_icon::classify(name, false),
                is_dir: false,
                full_path: PathBuf::from("/tmp").join(name),
            })
            .collect();
        ShellSidebarData {
            entries,
            loaded_count: names.len(),
            cwd: "/tmp".into(),
            ..Default::default()
        }
    }
    #[test]
    fn lowercase_l_expands_then_selects_child_without_changing_root() {
        let mut data = files(&["src", "other"]);
        data.entries[0].is_dir = true;
        let mut e = Explorer::default();
        e.open(&data, 0);
        assert!(e.expand_or_descend(&data));
        assert!(!e.expand_or_descend(&data));
        assert_eq!(e.cursor, 0);
        let mut child = data.entries[1].clone();
        child.full_path = "/tmp/src/child".into();
        data.entries.insert(1, child);
        e.refresh(&data);
        assert!(!e.expand_or_descend(&data));
        assert_eq!(e.cursor, 1);
        assert!(e.directory.is_none());
        assert!(!e.expand_or_descend(&data));
        assert_eq!(e.cursor, 1);
    }
    #[test]
    fn selection_survives_release_and_reverse_until_cleared() {
        let mut e = Explorer::default();
        let data = files(&["a", "b", "c", "d"]);
        e.open(&data, 0);
        e.space();
        e.space();
        e.extend(1, &data);
        e.extend(1, &data);
        e.extend(-1, &data);
        e.space_down = false;
        e.step(1, &data);
        assert_eq!(e.marked.len(), 3);
        e.space();
        assert_eq!(e.marked.len(), 2);
        e.close();
        assert!(e.marked.is_empty() && !e.space_down);
    }

    #[test]
    fn only_expanded_directories_contribute_rows() {
        use crate::ui::sidebar::collect_tree;
        let root = std::env::temp_dir().join(format!("nlsh-expanded-{}", uuid::Uuid::new_v4()));
        let a = root.join("a");
        let b = a.join("b");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join("leaf"), "test").unwrap();
        std::fs::write(root.join("zzz"), "sibling").unwrap();
        for (set, expected) in [
            (vec![], vec!["a", "zzz"]),
            (vec![a.clone()], vec!["a", "b", "zzz"]),
            (vec![a, b.clone()], vec!["a", "b", "leaf", "zzz"]),
            (vec![b], vec!["a", "zzz"]),
        ] {
            let data = collect_tree(&root, set.into_iter().collect(), false);
            assert_eq!(
                data.entries
                    .iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn origin_is_scoped_to_one_explorer_visit() {
        let mut e = Explorer::default();
        let mut data = files(&[]);
        data.cwd = "/work".into();
        e.open(&data, 0);
        assert!(!e.return_to_origin("/work"));
        e.browse("/work/src".into(), "/work");
        e.browse("/work/src/sub".into(), "/work/src");
        assert!(e.return_to_origin("/work/src/sub"));
        assert_eq!(e.directory.as_deref(), Some("/work"));
        assert!(e.active);
        e.close();
        data.cwd = "/other".into();
        e.open(&data, 0);
        e.browse("/".into(), "/other");
        assert!(e.return_to_origin("/"));
        assert_eq!(e.directory.as_deref(), Some("/other"));
    }

    #[test]
    fn refresh_keeps_selection_by_path_and_bounds_cursor() {
        let mut e = Explorer::default();
        let mut data = files(&["b", "c", "d"]);
        e.open(&data, 0);
        e.step(1, &data);
        data = files(&["a", "b", "c", "d"]);
        e.refresh(&data);
        assert_eq!(e.cursor, 2);
        assert_eq!(e.entry(&data).unwrap().name, "c");
        data = files(&["a", "b"]);
        e.refresh(&data);
        assert_eq!(e.entry(&data).unwrap().name, "b");
        e.refresh(&files(&[]));
        assert!(e.selected.is_none());
    }
    #[test]
    fn search_includes_unloaded_rows_and_resets_on_close() {
        let mut data = files(&["config.rs", "文件列表.rs", "picker.rs"]);
        data.loaded_count = 1;
        let mut e = Explorer::default();
        e.open(&data, 0);
        e.search("Pkr", &data);
        assert_eq!(e.entry(&data).unwrap().name, "picker.rs");
        e.search("z", &data);
        assert!(e.entry(&data).is_none());
        e.close();
        e.open(&data, 0);
        e.search("文表", &data);
        assert_eq!(e.entry(&data).unwrap().name, "文件列表.rs");
        e.browse("/tmp/src".into(), &data.cwd);
        assert!(e.entry(&data).is_none());
        e.close();
        assert!(e.directory.is_none() && e.query.is_none());
    }
    #[test]
    fn changed_rows_keep_their_slots_and_only_selection_has_a_stripe() {
        use crate::ui::cockpit::{render_cockpit, HitTarget, UiState};
        use crate::render::GlyphAtlas;
        use nlsh_layout::{LayoutTree, PaneRegistry};
        use nlsh_telemetry::TelemetrySnapshot;
        use std::collections::HashMap;
        let mut ui = UiState {
            shell_sidebar: files(&["a", "b", "c", "d"]),
            ..Default::default()
        };
        ui.explorer.open(&ui.shell_sidebar, 2);
        ui.motion.enabled = true;
        for entry in &ui.shell_sidebar.entries {
            ui.motion.mark_dir_added(entry.full_path.clone())
        }
        let mut atlas = GlyphAtlas::new(13.5);
        for _ in 0..5 {
            ui.motion.step_sidebar(
                0.016,
                true,
                nlsh_core::AgentKind::Shell,
                &[],
                0.,
                None,
                0,
                &[],
            );
            let out = render_cockpit(
                &mut atlas,
                &LayoutTree::new(),
                &PaneRegistry::new(),
                &HashMap::new(),
                &TelemetrySnapshot::default(),
                &ui,
                0,
            );
            let rects: Vec<_> = out
                .hits
                .iter()
                .filter(|h| matches!(h.target, HitTarget::SidebarFileSelect(_)))
                .map(|h| h.rect)
                .collect();
            assert_eq!(rects.len(), 4);
            for pair in rects.windows(2) {
                assert_eq!(pair[1][1] - pair[0][1], 24.);
            }
            let stripes = out
                .draw_list
                .layers
                .iter()
                .flat_map(|l| &l.rects)
                .filter(|r| r.rect[0] == rects[0][0] + 1. && r.rect[2] == 2. && r.rect[3] == 15.)
                .count();
            assert_eq!(stripes, 1);
        }
    }
}

#[test]
#[ignore = "需隔离桌面环境和测试文件"]
fn desktop_opener() {
    let path = PathBuf::from(std::env::var_os("NLSH_OPEN_FIXTURE").unwrap());
    assert!(open_default(path.parent().unwrap()).is_err());
    open_default(&path).unwrap();
}
