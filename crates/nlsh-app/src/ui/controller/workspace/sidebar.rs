use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn sidebar_cwd(&self) -> String {
        self.ui.explorer.directory.clone()
            .or_else(|| self.registry.get(self.layout.focused).map(|r| r.cwd.clone()))
            .unwrap_or_else(|| self.cwd.to_string_lossy().into_owned())
    }

    pub(in crate::ui::controller) fn refresh_sidebar_if_needed(&mut self, force: bool) {
        let cwd = self.sidebar_cwd();
        let cwd_changed = cwd != self.last_sidebar_cwd;
        if self.sidebar_pending || (!force && !cwd_changed
            && self.last_sidebar_refresh.elapsed() < Duration::from_secs(3)) {
            return;
        }
        let Some(rt) = &self.rt else { return };
        let loaded = if cwd_changed { 0 } else { self.ui.shell_sidebar.loaded_count };
        let explorer = &self.ui.explorer;
        let hide_dotfiles=explorer.hide_dotfiles;
        let expanded=if cwd_changed {HashSet::new()}else{explorer.expanded.clone()};
        let tx = self.async_tx.clone();
        let wake = self.wake_cb.clone();
        self.sidebar_pending = true;
        self.stage_refresh = false;
        self.last_sidebar_refresh = Instant::now();
        rt.spawn_blocking(move || {
            let mut data = collect_tree(Path::new(&cwd),expanded,hide_dotfiles);
            data.preserve_loaded_count(loaded);
            let runs = run_config::Catalog::discover(Path::new(&cwd));
            let _ = tx.send(AsyncResult::Sidebar(data, runs));
            wake();
        });
    }

    pub(in crate::ui::controller) fn apply_sidebar(&mut self, next_data: ShellSidebarData) {
        self.sidebar_pending = false;
        if !self.stage_pending && !self.stage_refresh {
            self.ui.git_busy = false;
        }
        if next_data.hide_dotfiles != self.ui.explorer.hide_dotfiles {
            self.refresh_sidebar_if_needed(true);
            return;
        }
        let cwd = next_data.cwd.clone();
        if self.sidebar_cwd() != cwd {
            self.last_sidebar_refresh = Instant::now() - Duration::from_secs(3);
            return;
        }
        let cwd_changed = cwd != self.last_sidebar_cwd;
        if cwd_changed {
            self.ui.explorer.expanded.clear();
            self.ui.explorer.marked.clear();
        } else if self.ui.explorer.expanded!=next_data.expanded {
            self.refresh_sidebar_if_needed(true);
            return;
        }
        if let Some(p) = &mut self.ui.git_picker {
            let old = p.target(self.ui.shell_sidebar.git.as_ref());
            let idx = p.selected;
            p.filter(next_data.git.as_ref());
            if let (Some((root, row)), Some(g)) = (old, &next_data.git) {
                if root == g.root {
                    p.selected = p.indices.iter().position(|&i| g.rows[i] == row)
                        .or_else(|| p.indices.iter().position(|&i| g.rows[i].path == row.path))
                        .unwrap_or(idx.min(p.indices.len().saturating_sub(1)));
                }
            }
            if p.indices.is_empty() { p.full = false; }
            self.diff_dirty = true;
        }
        if cwd_changed {
            self.ui.sidebar_scroll = 0;
            self.ui.motion.sidebar_scroll_visual = 0.0;
            self.last_sidebar_cwd = cwd;
            if !self.ui.shell_sidebar.entries.is_empty() {
                let first_paths: Vec<_> = next_data.entries.iter().take(14)
                    .map(|e| e.full_path.clone()).collect();
                self.ui.motion.mark_dir_changed(&first_paths);
            }
        } else {
            let old=&self.ui.shell_sidebar;
            if self.ui.motion.enabled {
                let changed=old.expanded!=next_data.expanded;
                let positions:HashMap<_,_>=old.entries.iter().enumerate()
                    .map(|(i,e)|(&e.full_path,i)).collect();
                let cursor=self.ui.explorer.cursor;
                let end=next_data.loaded_count.max(cursor.saturating_add(48));
                for (i,e) in next_data.entries.iter().take(end).enumerate() {
                    match positions.get(&e.full_path) {
                        None => self.ui.motion.mark_dir_added(e.full_path.clone()),
                        Some(&j) if changed && i!=j && i.abs_diff(cursor)<48 =>
                            self.ui.motion.tree_shift(e.full_path.clone(),i>j),
                        _=>{}
                    }
                }
            }
            self.ui.sidebar_scroll = self.ui.sidebar_scroll.min(next_data.entries.len().saturating_sub(1));
        }
        self.ui.explorer.refresh(&next_data);
        self.ui.shell_sidebar = next_data;
    }
}
