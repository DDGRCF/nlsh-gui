//! Freeze the selected paths when opening a dialog. All filesystem operations run on workers.
use crate::ui::cockpit::{point_in_rect, HitRegion, HitTarget, UiState};
use crate::render::{theme::*, DrawList, GlyphAtlas};
use anyhow::{ensure, Context, Result};
use std::{
    collections::HashSet,
    ffi::CString,
    fs,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Info,
    Rename,
    Trash,
}

#[derive(Debug, Clone)]
pub struct Item {
    path: PathBuf,
    meta: fs::Metadata,
}

#[derive(Debug, Clone)]
pub struct Dialog {
    pub id: uuid::Uuid,
    pub kind: Kind,
    pub root: PathBuf,
    pub paths: Vec<PathBuf>,
    pub items: Vec<Item>,
    pub text: String,
    pub replace: bool,
    pub scroll: usize,
    pub message: String,
    pub busy: bool,
}
impl Dialog {
    pub fn new(kind: Kind, root: PathBuf, paths: Vec<PathBuf>) -> Self {
        let text = if kind != Kind::Rename {
            String::new()
        } else if paths.len() == 1 {
            paths[0]
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            "{name}-{n}{ext}".into()
        };
        Self {
            id: uuid::Uuid::new_v4(),
            kind,
            root,
            paths,
            items: vec![],
            text,
            replace: true,
            scroll: 0,
            message: String::new(),
            busy: false,
        }
    }
    pub fn input(&mut self, s: &str) {
        if self.kind != Kind::Rename || self.busy {
            return;
        }
        if self.replace {
            self.text.clear();
            self.replace = false;
        }
        self.text.extend(
            s.chars()
                .filter(|c| !c.is_control())
                .take(512usize.saturating_sub(self.text.chars().count())),
        );
        if !self.items.is_empty() {
            self.message.clear();
        }
    }
    pub fn step(&mut self, by: isize) {
        self.scroll = self
            .scroll
            .saturating_add_signed(by)
            .min(self.paths.len().saturating_sub(1));
    }
    pub fn ready(&self) -> bool {
        !self.busy && !self.items.is_empty()
    }
    fn name(&self, i: usize) -> String {
        if self.paths.len() == 1 {
            return self.text.clone();
        }
        let path = &self.paths[i];
        let dir = self.items.get(i).is_some_and(|v| v.meta.is_dir());
        let stem = if dir {
            path.file_name()
        } else {
            path.file_stem()
        }
        .unwrap_or_default()
        .to_string_lossy();
        let ext = if dir {
            String::new()
        } else {
            path.extension()
                .map(|s| format!(".{}", s.to_string_lossy()))
                .unwrap_or_default()
        };
        // Insert the original filename last so braces in it are never interpreted.
        self.text
            .replace("{n}", &(i + 1).to_string())
            .replace("{ext}", &ext)
            .replace("{name}", &stem)
    }
    pub fn plan(&self) -> Result<Vec<PathBuf>> {
        if self.kind != Kind::Rename {
            return Ok(vec![]);
        }
        let mut used = HashSet::new();
        let mut targets = Vec::new();
        for (i, path) in self.paths.iter().enumerate() {
            let name = self.name(i);
            ensure!(
                !name.is_empty()
                    && name != "."
                    && name != ".."
                    && !name.contains(['/', '\0'])
                    && name.len() <= 255,
                "名称为空、过长或包含非法字符"
            );
            let target = path.with_file_name(&name);
            ensure!(used.insert(target.clone()), "重复名称 {}", name);
            targets.push(target);
        }
        ensure!(targets != self.paths, "请修改名称");
        Ok(targets)
    }
    pub fn execute(&self, targets: Vec<PathBuf>) -> Result<usize> {
        ensure!(
            self.ready() && self.items.len() == self.paths.len() && self.kind != Kind::Info,
            "操作无效"
        );
        ensure!(
            self.kind != Kind::Rename || targets.len() == self.paths.len(),
            "名称数量不匹配"
        );
        let selected: HashSet<_> = self.paths.iter().map(PathBuf::as_path).collect();
        for (i, item) in self.items.iter().enumerate() {
            let path = &item.path;
            ensure!(
                path.starts_with(&self.root)
                    && path != &self.root
                    && !path.ancestors().skip(1).any(|p| selected.contains(p)),
                "请勿同时操作目录及其子项"
            );
            item.verify()?;
            if self.kind == Kind::Rename {
                let target = &targets[i];
                if path != target {
                    ensure!(
                        matches!(fs::symlink_metadata(target),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
                        "目标已存在或不可访问 {}",
                        target.file_name().unwrap_or_default().to_string_lossy()
                    );
                }
            }
        }
        let mut done = 0;
        for (i, item) in self.items.iter().enumerate() {
            let path = &item.path;
            if self.kind == Kind::Rename && path == &targets[i] {
                continue;
            }
            let result = item.verify().and_then(|_| {
                if self.kind == Kind::Trash {
                    trash(path)
                } else {
                    rename(path, &targets[i])
                }
            });
            if let Err(error) = result {
                anyhow::bail!(
                    "已完成 {done} 项 · {error} · {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
            }
            done += 1;
        }
        Ok(done)
    }
}

impl Item {
    fn verify(&self) -> Result<()> {
        let m = fs::symlink_metadata(&self.path)
            .with_context(|| format!("无法读取 {}", self.path.display()))?;
        ensure!(
            (m.dev(), m.ino()) == (self.meta.dev(), self.meta.ino()),
            "项目已更换，请重新选择"
        );
        Ok(())
    }
    fn description(&self) -> String {
        let m = &self.meta;
        let ty = if m.is_symlink() {
            "链接"
        } else if m.is_dir() {
            "文件夹"
        } else {
            "文件"
        };
        let size = if m.is_dir() {
            String::new()
        } else {
            format!(" · {}", crate::ui::sidebar::format_bytes_human(m.len()))
        };
        let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
        let timestamp = m.mtime() as libc::time_t;
        let date = unsafe {
            if libc::localtime_r(&timestamp, tm.as_mut_ptr()).is_null() {
                String::new()
            } else {
                let t = tm.assume_init();
                format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}",
                    t.tm_year + 1900,
                    t.tm_mon + 1,
                    t.tm_mday,
                    t.tm_hour,
                    t.tm_min
                )
            }
        };
        format!("{ty}{size} · 权限 {:04o} · 修改 {date}", m.mode() & 0o7777)
    }
}
pub fn inspect(paths: Vec<PathBuf>) -> Result<Vec<Item>> {
    paths
        .into_iter()
        .map(|path| {
            let meta = fs::symlink_metadata(&path)
                .with_context(|| format!("无法读取 {}", path.display()))?;
            Ok(Item { path, meta })
        })
        .collect()
}
fn trash(path: &Path) -> Result<()> {
    let result = Command::new("gio")
        .args(["trash", "--"])
        .arg(path)
        .output()
        .context("无法使用系统回收站")?;
    if !result.status.success() {
        let message = String::from_utf8_lossy(&result.stderr);
        let reason = message.trim().rsplit(": ").next().unwrap_or_default();
        if reason.contains("not supported") {
            anyhow::bail!("该位置不支持回收站");
        }
        anyhow::bail!("移入回收站失败 {reason}");
    }
    Ok(())
}
fn rename(from: &Path, to: &Path) -> Result<()> {
    let a = CString::new(from.as_os_str().as_bytes())?;
    let b = CString::new(to.as_os_str().as_bytes())?;
    // Atomic no-replace even if another process creates the target after preview.
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn render(
    draw: &mut DrawList,
    atlas: &mut GlyphAtlas,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    ime: &mut [f32; 4],
) {
    let Some(d) = &ui.explorer.dialog else {
        return;
    };
    hits.clear();
    let edit = d.kind == Kind::Rename;
    let info = d.kind == Kind::Info;
    let n = d.paths.len();
    let head = if edit { 112. } else { 66. };
    let row = if info || edit { 44. } else { 26. };
    let visible = n.min(((ui.height - head - 94.) / row).clamp(1., 9.) as usize);
    let start = d.scroll.min(n - visible);
    let w = (ui.width - 28.).clamp(240., 548.);
    let h = head + row * visible as f32 + 66.;
    let x = (ui.width - w) / 2.;
    let y = (ui.height - h) / 2.;
    let layer = draw.add_layer(None);
    layer.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.48));
    layer.push_drop_shadow(x, y, w, h, 12., 28., 12., rgba_hex(0, 0.58));
    layer.push_gradient_rect(
        x,
        y,
        w,
        h,
        12.,
        rgba_hex(BG_L2, 1.),
        rgba_hex(BG_L1_FOCUSED, 1.),
        1.,
        rgba_hex(BORDER_STRONG, 0.95),
        0.08,
    );
    let left = x + 18.;
    let accent = if d.kind == Kind::Trash {
        STATUS_RED
    } else {
        ACCENT_PRIMARY
    };
    let (title, ok) = match d.kind {
        Kind::Info => (crate::ui::i18n::t("详情", "Info"), crate::ui::i18n::t("关闭", "Close")),
        Kind::Trash => (crate::ui::i18n::t("移到回收站", "Move to Trash"), crate::ui::i18n::t("移入", "Trash")),
        Kind::Rename => (crate::ui::i18n::t("重命名", "Rename"), crate::ui::i18n::t("改名", "Rename")),
    };
    layer.push_text(
        atlas,
        &format!("{title}   ·   {}–{} / {n}", start + 1, start + visible),
        left,
        y + 14.,
        14.,
        TEXT_PRIMARY,
        1.,
        false,
        true,
        Some(w - 36.),
    );
    let hint = if edit && n > 1 {
        crate::ui::i18n::t("{name} 原名 · {n} 序号 · {ext} 扩展名", "{name} stem · {n} # · {ext} ext")
    } else if d.kind == Kind::Trash {
        crate::ui::i18n::t("含文件夹内全部内容", "Includes folder contents")
    } else {
        d.root.to_str().unwrap_or("")
    };
    layer.push_text(
        atlas,
        hint,
        left,
        y + 39.,
        11.,
        TEXT_SECONDARY,
        1.,
        false,
        false,
        Some(w - 36.),
    );
    if edit {
        layer.push_rounded_rect(
            left,
            y + 62.,
            w - 36.,
            34.,
            6.,
            rgba_hex(
                if d.replace { accent } else { BG_L0 },
                if d.replace { 0.16 } else { 1. },
            ),
            1.,
            rgba_hex(accent, 0.7),
        );
        let mut input = format!(
            "{}{}",
            d.text,
            ui.ime_preedit.as_ref().map_or("", |p| p.0.as_str())
        );
        while !input.is_empty() && atlas.measure_text_width(&input, 13., false) > w - 64. {
            input.remove(0);
        }
        *ime = [
            left + 10. + atlas.measure_text_width(&input, 13., false),
            y + 70.,
            2.,
            18.,
        ];
        if !d.replace {
            input.push('│');
        }
        layer.push_text(
            atlas,
            &input,
            left + 10.,
            y + 70.,
            13.,
            TEXT_PRIMARY,
            1.,
            false,
            false,
            Some(w - 56.),
        );
    }
    for i in start..start + visible {
        let p = &d.paths[i];
        let text = p.strip_prefix(&d.root).unwrap_or(p).to_string_lossy();
        let yy = y + head + (i - start) as f32 * row;
        layer.push_text(
            atlas,
            &text,
            left,
            yy,
            12.,
            TEXT_PRIMARY,
            1.,
            false,
            false,
            Some(w - 36.),
        );
        if let Some(item) = d.items.get(i) {
            if info || edit {
                let line = if edit {
                    format!("→  {}", d.name(i))
                } else {
                    item.description()
                };
                layer.push_text(
                    atlas,
                    &line,
                    left,
                    yy + 18.,
                    11.,
                    if edit { accent } else { TEXT_SECONDARY },
                    1.,
                    false,
                    false,
                    Some(w - 36.),
                );
            }
        }
    }
    let bottom = y + h - 44.;
    let failed = !d.message.is_empty() && !d.ready();
    let note = if d.busy {
        crate::ui::i18n::t("处理中…", "Working…")
    } else if !d.message.is_empty() {
        &d.message
    } else if d.items.is_empty() {
        crate::ui::i18n::t("读取中…", "Loading…")
    } else if info {
        crate::ui::i18n::t("↑↓ 滚动    Esc 关闭", "↑↓ Scroll    Esc Close")
    } else if edit {
        crate::ui::i18n::t("Enter 确认    Esc 取消", "Enter Confirm    Esc Cancel")
    } else {
        crate::ui::i18n::t("Ctrl+Enter 确认    Esc 取消", "Ctrl+Enter Confirm    Esc Cancel")
    };
    layer.push_text(
        atlas,
        note,
        left,
        bottom + 7.,
        11.,
        if d.message.is_empty() {
            TEXT_SECONDARY
        } else {
            STATUS_RED
        },
        1.,
        false,
        false,
        Some(w - if info || failed { 120. } else { 198. }),
    );
    layer.push_rect(x + 16., bottom - 10., w - 32., 1., rgba_hex(BORDER_SUBTLE, 0.72));
    for (confirm, label, offset) in [(false, crate::ui::i18n::t("取消", "Cancel"), 168.), (true, ok, 90.)] {
        if (!confirm && info) || d.busy || (confirm && !info && !d.ready()) {
            continue;
        }
        let offset = if failed { 90. } else { offset };
        let rect = [x + w - offset, bottom, 72., 28.];
        let hover = point_in_rect(ui.hover_pos, rect);
        let color = if confirm { accent } else { TEXT_SECONDARY };
        layer.push_rounded_rect(
            rect[0],
            rect[1],
            72.,
            28.,
            6.,
            if confirm {
                rgba_hex(color, if hover { 0.28 } else { 0.18 })
            } else {
                rgba_hex(if hover { BG_HOVER } else { BG_L3 }, 0.88)
            },
            0.85,
            if confirm {
                rgba_hex(color, if hover { 0.7 } else { 0.45 })
            } else {
                rgba_hex(BORDER_SUBTLE, 0.95)
            },
        );
        let width = atlas.measure_text_width_bold(label, 12., false, confirm);
        layer.push_text(
            atlas,
            label,
            rect[0] + (72. - width) / 2.,
            super::super::cockpit::text_y_centered(rect[1], 28., 12.),
            12.,
            if confirm || hover { color } else { TEXT_SECONDARY },
            1.,
            false,
            confirm,
            None,
        );
        hits.push(HitRegion {
            rect,
            target: HitTarget::FileConfirm(confirm),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("nlsh-ops-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            for name in ["a.rs", "b.rs", "existing.rs"] {
                fs::write(root.join(name), name).unwrap();
            }
            Self(root)
        }
        fn dialog(&self, names: &[&str]) -> Dialog {
            let paths = names.iter().map(|n| self.0.join(n)).collect::<Vec<_>>();
            let mut d = Dialog::new(Kind::Rename, self.0.clone(), paths.clone());
            d.items = inspect(paths).unwrap();
            d
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn rename_validates_entire_set_before_writing() {
        let f = Fixture::new();
        let mut d = f.dialog(&["a.rs", "b.rs"]);
        for text in ["same", "../{name}", "/tmp/{n}", ""] {
            d.text = text.into();
            assert!(d.plan().is_err());
        }
        d.text = "intro-{n}{ext}".into();
        fs::write(f.0.join("intro-2.rs"), "reserved").unwrap();
        assert!(d.execute(d.plan().unwrap()).is_err());
        assert!(!f.0.join("intro-1.rs").exists());
        assert_eq!(
            fs::read_to_string(f.0.join("intro-2.rs")).unwrap(),
            "reserved"
        );
        d.text = "文档-{n}{ext}".into();
        assert_eq!(d.execute(d.plan().unwrap()).unwrap(), 2);
        assert_eq!(fs::read_to_string(f.0.join("文档-2.rs")).unwrap(), "b.rs");
    }
    #[test]
    fn replaced_source_and_nested_selection_are_rejected() {
        let f = Fixture::new();
        let mut d = f.dialog(&["a.rs"]);
        fs::rename(f.0.join("a.rs"), f.0.join("old")).unwrap();
        fs::write(f.0.join("a.rs"), "changed").unwrap();
        d.input("new");
        assert!(d.execute(d.plan().unwrap()).is_err());
        fs::create_dir(f.0.join("sub")).unwrap();
        fs::write(f.0.join("sub/file"), "child").unwrap();
        let d = f.dialog(&["sub", "sub/file"]);
        assert!(d.execute(d.plan().unwrap()).is_err());
        assert!(f.0.join("sub/file").exists());
    }
}
