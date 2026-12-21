//! 文件树快照和磁盘信息，供后台刷新使用。
use super::{file_icon, git, SIDEBAR_LAZY_BATCH, SIDEBAR_LAZY_PAGE};
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const MAX_DIR_INDEX: usize = 2000;

#[derive(Debug, Clone)]
pub struct DirEntryInfo {
    pub name: String,
    pub(in crate::ui) icon:file_icon::Icon,
    pub is_dir: bool,
    pub full_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct DiskSpaceInfo {
    #[cfg_attr(not(test), allow(dead_code))]
    pub total_bytes: u64,
    pub used_percent: u8,
}

#[derive(Debug, Clone, Default)]
pub struct ShellSidebarData {
    pub hide_dotfiles: bool,
    pub expanded: std::collections::HashSet<PathBuf>,
    pub git: Option<git::Status>,
    pub cwd: String,
    pub entries: Vec<DirEntryInfo>,
    pub loaded_count: usize,
    pub current_disk: Option<DiskSpaceInfo>,
}

impl ShellSidebarData {
    pub fn preserve_loaded_count(&mut self, prev_loaded: usize) {
        self.loaded_count = prev_loaded.max(SIDEBAR_LAZY_PAGE).min(self.entries.len());
    }

    pub fn ensure_lazy_window(&mut self, scroll_idx: usize, visible_rows: usize) -> Vec<PathBuf> {
        let needed = (scroll_idx + visible_rows + 8).min(self.entries.len());
        if needed <= self.loaded_count {
            return Vec::new();
        }
        let old = self.loaded_count;
        let next = (old + SIDEBAR_LAZY_BATCH)
            .max(needed)
            .min(self.entries.len());
        self.loaded_count = next;
        self.entries[old..next]
            .iter()
            .map(|e| e.full_path.clone())
            .collect()
    }
}

pub fn collect_shell_sidebar_data(cwd: &Path) -> ShellSidebarData {
    collect_tree(cwd, Default::default(), false)
}

// The worker enumerates only explicitly expanded branches. Bound the total
// number of indexed entries, including siblings awaiting insertion.
pub fn collect_tree(cwd:&Path,expanded:std::collections::HashSet<PathBuf>,hide_dotfiles:bool)->ShellSidebarData {
    let mut data = ShellSidebarData {
        git: git::status(cwd),
        cwd: cwd.to_string_lossy().into_owned(),
        expanded,hide_dotfiles,
        ..Default::default()
    };
    let mut pending=children(cwd,data.git.as_ref(),hide_dotfiles,MAX_DIR_INDEX);
    pending.reverse();
    while let Some(row)=pending.pop(){
        let budget=MAX_DIR_INDEX-data.entries.len()-pending.len()-1;
        if budget>0 && row.is_dir && data.expanded.contains(&row.full_path) {
            pending.extend(children(&row.full_path,data.git.as_ref(),hide_dotfiles,budget).into_iter().rev());
        }
        data.entries.push(row);
    }
    data.loaded_count=data.entries.len().min(SIDEBAR_LAZY_PAGE);
    data.current_disk = query_statvfs(cwd).map(|(total_bytes, used_percent)| DiskSpaceInfo {
        total_bytes,used_percent,
    });
    data
}

fn children(cwd:&Path,git:Option<&git::Status>,hide_dotfiles:bool,limit:usize)->Vec<DirEntryInfo>{
    let mut entries = Vec::new();
    if let Ok(rd) = std::fs::read_dir(cwd) {
        for item in rd.flatten().filter(|e| !hide_dotfiles || !e.file_name().as_bytes().starts_with(b".")).take(limit) {
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            let ft = match item.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            let is_dir = if ft.is_dir() {
                true
            } else if ft.is_symlink() {
                std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false)
            } else {
                false
            };
            entries.push(DirEntryInfo {
                icon:file_icon::classify(&name,is_dir),
                name,
                is_dir,
                full_path: path,
            });
        }
        // 已删除文件在文件系统列表中消失，保留一个可点击的差异入口。
        if let Some(git) = git {
            let present: std::collections::HashSet<_> =
                entries.iter().map(|e| e.full_path.clone()).collect();
            for (path, mark) in &git.marks {
                if *mark == 'D' && (!hide_dotfiles || !path.file_name().unwrap_or_default().as_bytes().starts_with(b".")) && path.parent()==Some(cwd) && !present.contains(path) {
                    entries.push(DirEntryInfo {
                        icon:file_icon::classify(&path.to_string_lossy(),false),
                        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                        is_dir: false,
                        full_path: path.clone(),
                    });
                }
            }
        }
        entries.sort_by(|a, b| {
            (
                a.name.starts_with('.'),
                !a.is_dir,
                a.name.to_ascii_lowercase(),
            )
                .cmp(&(
                    b.name.starts_with('.'),
                    !b.is_dir,
                    b.name.to_ascii_lowercase(),
                ))
        });
        entries.truncate(limit);
    }
    entries
}

fn query_statvfs(path: &Path) -> Option<(u64, u8)> {
    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut st) };
    if rc != 0 {
        return None;
    }
    let unit = if st.f_frsize > 0 {
        st.f_frsize as u64
    } else {
        st.f_bsize as u64
    };
    let total = (st.f_blocks as u64).saturating_mul(unit);
    if total == 0 {
        return None;
    }
    let free = (st.f_bfree as u64).saturating_mul(unit);
    let used = total.saturating_sub(free);
    let pct = ((used as f64 / total as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    Some((total, pct))
}

#[test]
fn dotfile_filter_applies_to_all_expanded_branches(){
    let dir=std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let sub=dir.join("src");
    std::fs::create_dir_all(&sub).unwrap();
    for name in [".env","src/.ignore","src/ok"]{std::fs::write(dir.join(name),"").unwrap();}
    let tree=collect_tree(&dir,[sub.clone()].into(),true);
    assert_eq!(tree.entries.len(),2);
    assert_eq!(tree.entries[1].name,"ok");
    assert_eq!(collect_tree(&dir,[sub].into(),false).entries.len(),4);
    std::fs::remove_dir_all(dir).unwrap();
}
