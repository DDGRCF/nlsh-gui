//! Git 状态和差异仅在后台读取。路径保留原始字节，显示时才转为文本。
use crate::ui::cockpit::{point_in_rect, HitRegion, HitTarget, UiState};
use crate::render::{theme::*, DrawList, GlyphAtlas};
use std::{
    collections::HashMap,
    ffi::OsStr,
    io::Read,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    old: Option<PathBuf>,
    group: usize,
    code: char,
}
const GROUPS: [&str; 4] = ["冲突", "已暂存", "工作区", "未跟踪"];
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub root: PathBuf,
    pub branch: String,
    pub count: usize,
    pub marks: HashMap<PathBuf, char>,
    pub rows: Vec<Change>,
}
fn command(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.current_dir(dir)
        .args(["--no-pager", "--literal-pathspecs"])
        .env("LC_ALL", "C")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null());
    c
}
fn path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(bytes))
}
pub fn status(cwd: &Path) -> Option<Status> {
    let root = command(cwd)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !root.status.success() {
        return None;
    }
    let root = path(root.stdout.strip_suffix(b"\n")?);
    let prefix = cwd
        .canonicalize()
        .ok()?
        .strip_prefix(&root)
        .ok()?
        .to_owned();
    let out = command(&root)
        .args([
            "status",
            "--porcelain=v1",
            "-z",
            "--branch",
            "--untracked-files=all",
            "--renames",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut fields = out.stdout.split(|b| *b == 0);
    let header = String::from_utf8_lossy(fields.next()?.strip_prefix(b"## ")?);
    let branch = header
        .trim_start_matches("No commits yet on ")
        .trim_start_matches("Initial commit on ")
        .split("...")
        .next()?
        .to_string();
    let mut s = Status {
        root,
        branch,
        ..Default::default()
    };
    while let Some(f) = fields.next() {
        if f.len() < 4 {
            continue;
        }
        let xy = &f[..2];
        let file = path(&f[3..]);
        let old = if xy.contains(&b'R') || xy.contains(&b'C') {
            Some(path(fields.next()?))
        } else {
            None
        };
        s.count += 1;
        let conflict = xy.contains(&b'U') || xy == b"AA" || xy == b"DD";
        let code = if conflict {
            '!'
        } else if xy[1] != b' ' {
            xy[1] as char
        } else {
            xy[0] as char
        };
        for p in std::iter::once(&file).chain(old.iter().filter(|_| xy.contains(&b'R'))) {
            if let Ok(rel) = p.strip_prefix(&prefix) {
                let mut path=cwd.to_owned();
                let target=cwd.join(rel);
                for part in rel.iter(){
                    path.push(part);
                    let mark=if conflict {'!'} else if path==target{code}else{'●'};
                    let m=s.marks.entry(path.clone()).or_insert(mark);
                    if conflict {*m='!';}
                }
            }
        }
        let mut add = |group, code| {
            s.rows.push(Change {
                path: file.clone(),
                old: if matches!(code, 'R' | 'C') {
                    old.clone()
                } else {
                    None
                },
                group,
                code,
            })
        };
        if conflict {
            add(0, '!')
        } else if xy == b"??" {
            add(3, '?')
        } else {
            for (i, b) in xy.iter().enumerate() {
                if *b != b' ' {
                    add(i + 1, *b as char)
                }
            }
        }
    }
    s.rows.sort_by_key(|r| r.group);
    Some(s)
}
pub fn color(code: char) -> u32 {
    match code {
        'A' => STATUS_GREEN,
        'D' | '!' => STATUS_RED,
        '?' => ACCENT_NL,
        'R' | 'C' => ACCENT_BASH,
        _ => STATUS_ORANGE,
    }
}
pub type Target = (PathBuf, Change);
pub fn toggle((root, row): &Target) -> Result<(), String> {
    if row.group == 0 {
        return Err("请先在终端解决冲突".into());
    }
    if root
        .join(&row.path)
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir())
    {
        return Err("目录或子模块请在终端处理".into());
    }
    if !status(root).is_some_and(|s| s.root == *root && s.rows.contains(row)) {
        return Err("Git 状态已变化，请核对后重试".into());
    }
    let mut c = command(root);
    if row.group == 1 {
        let head = command(root)
            .args(["rev-parse", "--verify", "HEAD"])
            .output()
            .map_err(|e| e.to_string())?;
        if head.status.success() {
            c.args(["restore", "--staged", "--"]);
        } else {
            c.args(["rm", "--cached", "--"]);
        }
    } else {
        c.args(["add", "--"]);
    }
    c.arg(&row.path);
    if row.code == 'R' {
        c.args(&row.old);
    }
    let out = c.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .next()
            .unwrap_or("Git 操作失败")
            .to_string())
    }
}
pub fn diff((root, row): &Target) -> Vec<String> {
    if row.group == 3
        && !root
            .join(&row.path)
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() || m.is_symlink())
    {
        return vec!["无法预览此文件类型".into()];
    }
    let mut c = command(root);
    c.args(["diff", "--no-color", "--no-ext-diff", "--no-textconv"]);
    match row.group {
        1 => {
            c.args(["--cached", "--find-renames", "--"]);
            c.args(&row.old);
        }
        3 => {
            c.args(["--no-index", "--", "/dev/null"]);
        }
        _ => {
            c.arg("--");
        }
    }
    let Ok(mut child) = c
        .arg(&row.path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return vec!["无法启动 Git".into()];
    };
    const LIMIT: u64 = 1024 * 1024;
    let mut bytes = vec![];
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes);
    let truncated = bytes.len() > LIMIT as usize;
    if truncated {
        let _ = child.kill();
    }
    let exit = child.wait().ok().and_then(|s| s.code());
    if read.is_err() || (!truncated && exit != Some(0) && !(row.group == 3 && exit == Some(1))) {
        return vec!["无法读取差异，请刷新后重试".into()];
    }
    let mut lines: Vec<_> = String::from_utf8_lossy(&bytes)
        .lines()
        .take(10001)
        .map(|s| {
            s.chars()
                .take(4096)
                .collect::<String>()
                .replace('\t', "    ")
        })
        .collect();
    if truncated || lines.len() > 10000 {
        lines.truncate(10000);
        lines.push("预览已截断，请在终端查看完整差异".into());
    }
    if lines.is_empty() {
        lines.push("没有可显示的差异".into());
    }
    lines
}
#[derive(Debug, Default, Clone)]
pub struct Picker {
    pub query: String,
    pub indices: Vec<usize>,
    pub selected: usize,
    pub scroll: usize,
    pub full: bool,
    pub preview: Option<Target>,
    pub lines: Vec<String>,
    pub error: Option<String>,
}
impl Picker {
    pub fn filter(&mut self, s: Option<&Status>) {
        self.indices.clear();
        self.selected = 0;
        let query = self.query.to_lowercase();
        if let Some(s) = s {
            for (i, r) in s.rows.iter().enumerate() {
                if query.is_empty() || {
                    let name = r.path.to_string_lossy().to_lowercase();
                    let mut chars = name.chars();
                    query.chars().all(|q| chars.any(|c| c == q))
                } {
                    self.indices.push(i)
                }
            }
        }
    }
    pub fn target(&self, s: Option<&Status>) -> Option<Target> {
        let s = s?;
        Some((
            s.root.clone(),
            s.rows.get(*self.indices.get(self.selected)?)?.clone(),
        ))
    }
    pub fn step(&mut self, n: i32) {
        self.selected = self
            .selected
            .saturating_add_signed(n as isize)
            .min(self.indices.len().saturating_sub(1));
    }
    fn preview_rows(&self,height:f32,busy:bool)->usize {
        let h=(height*0.80).clamp(160.,650.);
        let status=if busy || self.error.is_some(){36.}else{6.};
        ((h-crate::ui::menu::FOOTER-status-56.)/19.).max(1.) as usize
    }
    pub fn pan(&mut self, n: i32, height: f32,busy:bool) {
        self.scroll = self.scroll.saturating_add_signed(n as isize).min(
            self.lines
                .len()
                .saturating_sub(self.preview_rows(height,busy)),
        );
    }
}

pub fn render(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    p: &Picker,
    hits: &mut Vec<HitRegion>,
) {
    let s = ui.shell_sidebar.git.as_ref();
    let w = (ui.width * 0.86).clamp(260., 1000.);
    let h = (ui.height * 0.80).clamp(160., 650.);
    let x = ((ui.width - w) * 0.5).floor();
    let y = ((ui.height - h) * 0.5).floor();
    let layer = draw.add_layer(None);
    layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.56));
    layer.push_drop_shadow(x, y, w, h, 12., 28., 12., rgba_hex(0, 0.58));
    layer.push_gradient_rect(
        x,
        y,
        w,
        h,
        12.,
        rgba_hex(BG_L2, 1.),
        rgba_hex(BG_L1, 1.),
        1.,
        rgba_hex(BORDER_STRONG, 0.95),
        0.07,
    );
    hits.push(HitRegion {
        rect: [x, y, w, h],
        target: HitTarget::GitArea,
    });
    let left = if p.full {
        0.
    } else if w < 610. {
        w
    } else {
        (w * 0.32).max(264.)
    };
    let status = ui.git_busy || p.error.is_some();
    crate::ui::menu::footer(layer, atlas, ui, hits, [x, y + h, w]);
    let bottom = y + h - crate::ui::menu::FOOTER - if status {36.}else{6.};
    if status {
    layer.push_rect(x, bottom, w, 1., rgba_hex(BORDER_STRONG, 1.));
    let help = crate::ui::i18n::t("更新中…", "Updating…");
    layer.push_text(
        atlas,
        p.error.as_deref().unwrap_or(help),
        x + 16.,
        bottom + 10.,
        12.,
        if p.error.is_some() {
            STATUS_RED
        } else {
            TEXT_SECONDARY
        },
        1.,
        false,
        false,
        Some(w - 30.),
    );
    }
    if !p.full {
        let title = match s {
            Some(s) if crate::ui::i18n::is_en() => format!("Git   /   {}    ·    {} files", s.branch, s.count),
            Some(s) => format!("Git   /   {}    ·    {} 个文件", s.branch, s.count),
            None => "Git".into(),
        };
        layer.push_text(
            atlas,
            &title,
            x + 16.,
            y + 15.,
            14.,
            TEXT_PRIMARY,
            1.,
            false,
            true,
            Some(left - 30.),
        );
        layer.push_rounded_rect(
            x + 12.,
            y + 43.,
            left - 24.,
            32.,
            7.,
            rgba_hex(BG_L0, 1.),
            1.,
            rgba_hex(BORDER_SUBTLE, 0.9),
        );
        let query = if p.query.is_empty() {
            crate::ui::i18n::t("筛选文件…", "Filter files…").into()
        } else {
            format!("{}│", p.query)
        };
        layer.push_text(
            atlas,
            &query,
            x + 22.,
            y + 51.,
            12.,
            if p.query.is_empty() {
                TEXT_MUTED
            } else {
                TEXT_PRIMARY
            },
            1.,
            false,
            false,
            Some(left - 42.),
        );
        if p.indices.is_empty() {
            let msg = match s {
                None => crate::ui::i18n::t("非 Git 仓库", "No Git repo"),
                Some(s) if s.count == 0 => crate::ui::i18n::t("工作区干净", "Clean"),
                _ => crate::ui::i18n::t("无匹配", "No matches"),
            };
            layer.push_text(
                atlas,
                msg,
                x + 16.,
                y + 94.,
                12.,
                TEXT_SECONDARY,
                1.,
                false,
                false,
                Some(left - 30.),
            );
        }
        if let Some(s) = s {
            let visible = ((bottom - y - 88.) / 32.).max(1.) as usize;
            let start = p
                .selected
                .saturating_sub(visible / 2)
                .min(p.indices.len().saturating_sub(visible));
            for (i, &idx) in p.indices.iter().enumerate().skip(start).take(visible) {
                let r = &s.rows[idx];
                let top = y + 84. + (i - start) as f32 * 32.;
                let rect = [x + 8., top, left - 16., 31.];
                hits.push(HitRegion {
                    rect,
                    target: HitTarget::GitRow(i),
                });
                let mut highlight=rect;
                if i==p.selected {highlight[1]+=ui.menu_motion.offset(i,i-start,visible,32.);}
                super::explorer::draw_row(layer, highlight, i == p.selected, ui.window_focused,
                    point_in_rect(ui.hover_pos, rect));
                layer.push_text(
                    atlas,
                    &r.code.to_string(),
                    x + 18.,
                    top + 8.,
                    12.,
                    color(r.code),
                    1.,
                    true,
                    true,
                    None,
                );
                let name = r.path.to_string_lossy();
                let limit = ((left - 112.) / 7.5).max(5.) as usize;
                let label = if name.chars().count() > limit {
                    format!(
                        "…{}",
                        name.chars()
                            .skip(name.chars().count() - limit)
                            .collect::<String>()
                    )
                } else {
                    name.into_owned()
                };
                layer.push_text(
                    atlas,
                    &label,
                    x + 40.,
                    top + 8.,
                    12.,
                    TEXT_PRIMARY,
                    1.,
                    false,
                    false,
                    Some(left - 102.),
                );
                layer.push_text(
                    atlas,
                    crate::ui::i18n::tr(GROUPS[r.group]),
                    x + left - 54.,
                    top + 9.,
                    11.,
                    if r.group == 1 {
                        STATUS_GREEN
                    } else {
                        TEXT_SECONDARY
                    },
                    0.9,
                    false,
                    false,
                    None,
                );
            }
        }
    }
    if left >= w {
        return;
    }
    let dx = x + left;
    let dw = w - left;
    hits.push(HitRegion {
        rect: [dx, y, dw, bottom - y],
        target: HitTarget::GitDiff,
    });
    if left > 0. {
        layer.push_rect(dx, y + 1., 1., (bottom - y - 1.).max(0.), rgba_hex(BORDER_SUBTLE, 0.95));
    }
    let Some((_, r)) = p.target(s) else { return };
    let title = format!("{}   /   {}", crate::ui::i18n::tr(GROUPS[r.group]), r.path.display());
    layer.push_text(
        atlas,
        &title,
        dx + 16.,
        y + 14.,
        13.,
        TEXT_PRIMARY,
        1.,
        false,
        true,
        Some(dw - 110.),
    );
    let visible = p.preview_rows(ui.height,ui.git_busy);
    let start = p.scroll.min(p.lines.len().saturating_sub(visible));
    let pos = if p.lines.is_empty() {
        crate::ui::i18n::t("读取中…", "Loading…").into()
    } else {
        format!("{}/{}", start + 1, p.lines.len())
    };
    let pos_w = atlas.measure_text_width(&pos, 10.5, true) + 12.;
    let pos_x = dx + dw - 14. - pos_w;
    layer.push_rounded_rect(
        pos_x,
        y + 12.,
        pos_w,
        19.,
        5.,
        rgba_hex(BG_L3, 0.8),
        0.75,
        rgba_hex(BORDER_SUBTLE, 0.9),
    );
    layer.push_text(
        atlas,
        &pos,
        pos_x + 6.,
        super::super::cockpit::text_y_centered(y + 12., 19., 10.5),
        10.5,
        TEXT_SECONDARY,
        1.,
        true,
        false,
        None,
    );
    let code_y = y + 40.;
    let code_h = (bottom - code_y - 6.).max(24.);
    layer.push_rounded_rect(
        dx + 10.,
        code_y,
        (dw - 20.).max(10.),
        code_h,
        8.,
        rgba_hex(BG_L0, 0.96),
        1.,
        rgba_hex(BORDER_SUBTLE, 0.85),
    );
    for (i, line) in p.lines.iter().enumerate().skip(start).take(visible) {
        let top = code_y + 6. + (i - start) as f32 * 19.;
        if top + 19. > code_y + code_h {
            break;
        }
        let is_meta = line.starts_with("diff --git ")
            || line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ");
        let (col, tint) = if is_meta {
            (TEXT_MUTED, None)
        } else if line.starts_with('+') {
            (STATUS_GREEN, Some(STATUS_GREEN))
        } else if line.starts_with('-') {
            (STATUS_RED, Some(STATUS_RED))
        } else if line.starts_with("@@") {
            (ACCENT_BASH, Some(ACCENT_BASH))
        } else {
            (TEXT_SECONDARY, None)
        };
        if let Some(bg_col) = tint {
            layer.push_rect(dx + 11., top, (dw - 22.).max(4.), 19., rgba_hex(bg_col, 0.095));
        }
        layer.push_text(
            atlas,
            &format!("{:>4}", i + 1),
            dx + 16.,
            top + 2.,
            11.,
            TEXT_MUTED,
            0.85,
            true,
            false,
            None,
        );
        layer.push_text(
            atlas,
            line,
            dx + 52.,
            top + 2.,
            12.,
            col,
            1.,
            true,
            false,
            Some((dw - 68.).max(10.)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    struct Repo(PathBuf);
    impl Repo {
        fn new() -> Self {
            let r = Self(std::env::temp_dir().join(format!("nlsh-git-{}", uuid::Uuid::new_v4())));
            fs::create_dir(&r.0).unwrap();
            r.run(&["init", "-q", "-b", "main"]);
            r
        }
        fn run(&self, args: &[&str]) {
            let out = command(&self.0)
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{:?}", out);
        }
        fn write(&self, name: &str, data: &str) {
            fs::write(self.0.join(name), data).unwrap();
        }
    }
    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn literal_paths_and_unborn_branch() {
        let r = Repo::new();
        r.write("a[1] 文.txt", "one\n");
        r.write("a1 文.txt", "two\n");
        let s = status(&r.0).unwrap();
        assert_eq!(s.branch, "main");
        let mut p = Picker::default();
        p.query = "A[文".into();
        p.filter(Some(&s));
        assert_eq!(p.indices.len(), 1);
        let t = p.target(Some(&s)).unwrap();
        assert!(diff(&t).contains(&"+one".to_string()));
        toggle(&t).unwrap();
        assert!(toggle(&t).is_err());
        let s = status(&r.0).unwrap();
        assert_eq!(s.rows[0].code, 'A');
        assert_eq!(s.rows[1].code, '?');
        toggle(&(r.0.clone(), s.rows[0].clone())).unwrap();
        assert!(status(&r.0).unwrap().rows.iter().all(|r| r.code == '?'));
    }
    #[test]
    fn split_diffs_and_parent_marks() {
        let r = Repo::new();
        fs::create_dir(r.0.join("src")).unwrap();
        r.write("src/test.rs", "base\n");
        r.write("removed", "gone\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-qm", "base"]);
        r.write("src/test.rs", "index\n");
        r.run(&["add", "."]);
        r.write("src/test.rs", "work\n");
        fs::remove_file(r.0.join("removed")).unwrap();
        let s = status(&r.0).unwrap();
        assert_eq!(s.count, 2);
        assert_eq!(s.marks[&r.0.join("src")], '●');
        assert_eq!(s.marks[&r.0.join("removed")], 'D');
        let sub = status(&r.0.join("src")).unwrap();
        assert_eq!(sub.marks[&r.0.join("src/test.rs")], 'M');
        let rows: Vec<_> = s
            .rows
            .iter()
            .filter(|c| c.path.ends_with("test.rs"))
            .collect();
        assert_eq!(rows.len(), 2);
        for (row, expected) in rows.into_iter().zip(["+index", "+work"]) {
            assert!(diff(&(r.0.clone(), row.clone())).contains(&expected.to_string()));
        }
        let data = crate::ui::sidebar::collect_shell_sidebar_data(&r.0);
        assert!(data.entries.iter().any(|e| e.name == "removed"));
    }
    #[test]
    fn rename_unstage_preserves_file() {
        let r = Repo::new();
        r.write("old", "test");
        r.run(&["add", "."]);
        r.run(&["commit", "-qm", "base"]);
        r.run(&["mv", "old", "new"]);
        let row = status(&r.0).unwrap().rows.remove(0);
        assert_eq!(row.code, 'R');
        toggle(&(r.0.clone(), row)).unwrap();
        assert!(r.0.join("new").exists());
        assert!(status(&r.0).unwrap().rows.iter().all(|r| r.group != 1));
    }
}
