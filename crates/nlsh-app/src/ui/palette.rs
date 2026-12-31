//! Searchable commands and files. Keep the filtered rows stable between draw and click.
use super::cockpit::{point_in_rect, text_y_centered, HitRegion, HitTarget, UiState};
use crate::render::{theme::*, DrawList, GlyphAtlas};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub(crate) enum Command {
    Hosts,
    Connect(String),
    Attach(String),
    Model,
    Settings,
    Launch,
    Projects,
    Picker,
    Files,
    Git,
    Notices,
    Run,
    Zoom,
    Float,
    Undo,
    Redo,
    Open(PathBuf),
}
use Command::*;
const COMMANDS: &[(&str, &str, &str, Command)] = &[
    ("模型设置", "", "model qwen 千问", Model),
    ("新建面板", "Alt+A", "agent shell 终端", Launch),
    ("切换工程", "Alt+W", "project workspace", Projects),
    ("查找面板", "Alt+P", "pane picker", Picker),
    ("浏览文件", "Alt+E", "explorer files 目录", Files),
    ("Git 改动", "Alt+G", "diff", Git),
    ("运行与任务", "Alt+R", "run task tasks.json", Run),
    ("远程主机", "Alt+O", "ssh remote", Hosts),
    ("任务看板", "Alt+N", "board kanban notices 通知 未读 审批", Notices),
    ("放大或还原", "Alt+Z", "zoom 最大化", Zoom),
    ("悬浮或放回", "Alt+F", "float", Float),
    ("撤销布局", "Alt+U", "undo", Undo),
    ("重做布局", "Alt+Shift+U", "redo", Redo),
    ("外观与设置", "Ctrl+,", "settings font 字体", Settings),
];
#[derive(Clone, Debug)]
pub(crate) struct Palette {
    pub id: uuid::Uuid,
    pub root: Option<PathBuf>,
    pub cursor: usize,
    query: String,
    pub is_hosts: bool,
    pub session_host: Option<String>,
    empty: String,
    loading: bool,
    entries: Vec<(String, &'static str, String, Command)>,
    rows: Vec<usize>,
}
impl Palette {
    pub fn new(root: Option<PathBuf>) -> Self {
        let loading = root.is_some();
        let entries = if loading {
            vec![]
        } else {
            COMMANDS
                .iter()
                .map(|(s, k, a, c)| {
                    (
                        s.to_string(),
                        *k,
                        format!("{s} {k} {a}").to_lowercase(),
                        c.clone(),
                    )
                })
                .collect()
        };
        let rows = (0..entries.len()).collect();
        Self {
            id: uuid::Uuid::new_v4(),
            root,
            cursor: 0,
            query: String::new(),
            is_hosts: false,
            session_host: None,
            empty: String::new(),
            loading,
            entries,
            rows,
        }
    }
    pub fn hosts(&mut self, names: Vec<String>) {
        self.is_hosts = true;
        self.entries = names
            .into_iter()
            .map(|n| (n.clone(), "SSH", n.to_lowercase(), Connect(n)))
            .collect();
        self.filter();
    }
    pub fn begin_sessions(&mut self, host: String) {
        self.id = uuid::Uuid::new_v4();
        self.entries.clear();
        self.rows.clear();
        self.query.clear();
        self.cursor = 0;
        self.is_hosts = false;
        self.empty = "正在读取远程会话…".into();
        self.session_host = Some(host);
    }
    pub fn sessions(&mut self, names: anyhow::Result<Vec<String>>) {
        let Some(host) = self.session_host.as_ref() else {
            return;
        };
        match names {
            Ok(names) => {
                self.empty = if names.is_empty() {
                    "无后台会话 · Esc 返回后输入 主机/会话名 新建"
                } else {
                    "没有匹配项"
                }
                .into();
                self.entries = names
                    .into_iter()
                    .map(|n| {
                        (
                            n.clone(),
                            "接回",
                            n.to_lowercase(),
                            Attach(format!("{host}/{n}")),
                        )
                    })
                    .collect();
                self.filter();
            }
            Err(e) => self.empty = e.to_string(),
        }
    }
    pub fn files(&mut self, paths: Vec<PathBuf>) {
        let Some(root) = &self.root else { return };
        self.loading = false;
        self.entries = paths
            .into_iter()
            .map(|p| {
                let label = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .into_owned();
                let key = label.to_lowercase();
                (label, "", key, Open(p))
            })
            .collect();
        self.filter();
    }
    pub fn step(&mut self, d: isize) {
        self.cursor = self
            .cursor
            .saturating_add_signed(d)
            .min(self.rows.len().saturating_sub(1));
    }
    pub fn selected(&self, i: usize) -> Option<Command> {
        Some(self.entries[*self.rows.get(i)?].3.clone())
    }
    pub fn backspace(&mut self) {
        self.query.pop();
        self.filter();
    }
    pub fn type_text(&mut self, s: &str) {
        self.query.extend(
            s.chars()
                .filter(|c| !c.is_control())
                .take(128usize.saturating_sub(self.query.chars().count())),
        );
        self.filter();
    }
    fn filter(&mut self) {
        self.cursor = 0;
        let q = self.query.trim().to_lowercase();
        self.rows.clear();
        // Keep the explicitly typed destination first. Fuzzy matches require selection.
        if self.is_hosts {
            self.entries.retain(|(_, kind, _, _)| *kind == "SSH");
            let dest = self.query.trim();
            if !dest.is_empty() && !self.entries.iter().any(|(name, _, _, _)| name == dest) {
                self.entries.insert(
                    0,
                    (
                        dest.into(),
                        "直接连接",
                        dest.to_lowercase(),
                        Connect(dest.into()),
                    ),
                );
            }
        }
        for (i, (_, _, key, _)) in self.entries.iter().enumerate() {
            let mut it = key.chars();
            if q.chars().all(|ch| it.any(|c| c == ch)) {
                self.rows.push(i);
            }
        }
        if !q.is_empty() {
            self.rows.sort_by_key(|&i| {
                let key = &self.entries[i].2;
                (key != &q, !key.starts_with(&q), !key.contains(&q), if self.is_hosts { 0 } else { key.len() })
            });
        }
    }
    pub fn render(
        &self,
        draw: &mut DrawList,
        atlas: &mut GlyphAtlas,
        ui: &UiState,
        hits: &mut Vec<HitRegion>,
    ) -> [f32; 4] {
        let l = draw.add_layer(None);
        let w = (ui.width - 32.).clamp(260., 540.);
        let n = (((ui.height - 120.) / 34.).clamp(1., 8.) as usize).min(self.entries.len().max(2));
        let h = 86. + 34. * n as f32;
        let x = ((ui.width - w) / 2.).round();
        let y = ((ui.height - h) * 0.38).round();
        l.push_rect(0., 0., ui.width, ui.height, rgba_hex(0, 0.46));
        l.push_drop_shadow(x, y, w, h, 12., 28., 12., rgba_hex(0, 0.56));
        l.push_gradient_rect(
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
        hits.push(HitRegion {
            rect: [x, y, w, h],
            target: HitTarget::Palette(None),
        });
        let mut text = self.query.clone();
        if let Some((s, _)) = &ui.ime_preedit {
            text.push_str(s);
        }
        let session_label = if super::i18n::is_en() {
            format!("{}   /   Sessions", self.session_host.as_deref().unwrap_or(""))
        } else {
            format!("{}   /   会话", self.session_host.as_deref().unwrap_or(""))
        };
        let placeholder = if self.session_host.is_some() {
            &session_label
        } else if self.is_hosts {
            super::i18n::t("SSH 别名或 user@host", "SSH alias or user@host")
        } else if self.root.is_some() {
            super::i18n::t("搜索文件…", "Search files…")
        } else {
            super::i18n::t("搜索命令…", "Search commands…")
        };
        let tw = atlas.measure_text_width(&text, 13., false).min(w - 46.);
        let cx = x + 16. + tw;
        l.push_text(
            atlas,
            if text.is_empty() { placeholder } else { &text },
            x + 19.,
            y + 14.,
            13.,
            if text.is_empty() {
                TEXT_MUTED
            } else {
                TEXT_PRIMARY
            },
            1.,
            false,
            false,
            Some(w - 40.),
        );
        l.push_rect(
            cx + if text.is_empty() { 0. } else { 4. },
            y + 13.,
            1.5,
            18.,
            rgba_hex(ACCENT_PRIMARY, 1.),
        );
        l.push_rect(x + 12., y + 44., w - 24., 1., rgba_hex(BORDER_SUBTLE, 1.));
        let start = self
            .cursor
            .saturating_sub(n / 2)
            .min(self.rows.len().saturating_sub(n));
        if self.rows.is_empty() {
            l.push_text(
                atlas,
                if self.session_host.is_some() {
                    &self.empty
                } else if self.is_hosts {
                    if self.query.is_empty() {
                        super::i18n::t("无 SSH 别名，直接输入地址", "Type user@host to connect")
                    } else {
                        super::i18n::t("Enter 连接主机", "Enter to connect")
                    }
                } else if self.loading {
                    super::i18n::t("读取中…", "Loading…")
                } else {
                    super::i18n::t("无匹配", "No matches")
                },
                x + 20.,
                y + 62.,
                12.,
                TEXT_MUTED,
                1.,
                false,
                false,
                None,
            );
        }
        for (row, &idx) in self.rows.iter().skip(start).take(n).enumerate() {
            let (label, key, _, _) = &self.entries[idx];
            let i = start + row;
            let r = [x + 8., y + 51. + 34. * row as f32, w - 16., 32.];
            if i == self.cursor || point_in_rect(ui.hover_pos, r) {
                l.push_gradient_rect(
                    r[0],
                    r[1],
                    r[2],
                    r[3],
                    7.,
                    rgba_hex(ACCENT_PRIMARY, if i == self.cursor { 0.2 } else { 0.08 }),
                    rgba_hex(ACCENT_PRIMARY, if i == self.cursor { 0.11 } else { 0.05 }),
                    if i == self.cursor { 1. } else { 0. },
                    if i == self.cursor { rgba_hex(ACCENT_PRIMARY, 0.35) } else { [0.; 4] },
                    if i == self.cursor { 0.05 } else { 0. },
                );
                if i == self.cursor {
                    l.push_rounded_rect(r[0] + 1., r[1] + 7., 2.5, r[3] - 14., 1.25, rgba_hex(ACCENT_PRIMARY, 0.95), 0., [0.; 4]);
                }
            }
            let kw = atlas.measure_text_width(key, 10.5, true);
            let kbd_pad = if key.is_empty() { 0. } else { 12. };
            l.push_text(
                atlas,
                super::i18n::tr(label),
                x + 21.,
                text_y_centered(r[1], 32., 12.5),
                12.5,
                TEXT_PRIMARY,
                1.,
                false,
                i == self.cursor,
                Some(w - 54. - kw - kbd_pad),
            );
            if !key.is_empty() {
                let cap_w = kw + 12.;
                let cap_x = x + w - 18. - cap_w;
                let cap_y = r[1] + 7.;
                l.push_rounded_rect(
                    cap_x,
                    cap_y,
                    cap_w,
                    18.,
                    4.,
                    rgba_hex(BG_L3, 0.8),
                    0.75,
                    rgba_hex(BORDER_SUBTLE, 0.95),
                );
                l.push_text(
                    atlas,
                    key,
                    cap_x + 6.,
                    text_y_centered(cap_y, 18., 10.5),
                    10.5,
                    if i == self.cursor { TEXT_PRIMARY } else { TEXT_SECONDARY },
                    1.,
                    true,
                    false,
                    None,
                );
            }
            hits.push(HitRegion {
                rect: r,
                target: HitTarget::Palette(Some(i)),
            });
        }
        let pairs: &[(&str, &str)] = if self.is_hosts {
            &[("↑↓", super::i18n::t("选择", "Select")), ("Enter", super::i18n::t("连接", "Connect")), ("Tab", super::i18n::t("会话", "Sessions")), ("Esc", super::i18n::t("返回", "Back"))]
        } else {
            &[("↑↓", super::i18n::t("选择", "Select")), ("Enter", super::i18n::t("打开", "Open")), ("Esc", super::i18n::t("返回", "Back"))]
        };
        let mut lx = x + 18.;
        let fy = y + h - 25.;
        for &(k, act) in pairs {
            let kw = atlas.measure_text_width(k, 10.5, false) + 10.;
            let aw = atlas.measure_text_width(act, 11., false);
            if lx + kw + 5. + aw > x + w - 14. {
                break;
            }
            l.push_rounded_rect(lx, fy - 1.5, kw, 17., 4., rgba_hex(BG_L3, 0.72), 0.75, rgba_hex(BORDER_SUBTLE, 0.9));
            l.push_text(atlas, k, lx + 5., text_y_centered(fy - 1.5, 17., 10.5), 10.5, TEXT_PRIMARY, 0.92, false, false, None);
            l.push_text(atlas, act, lx + kw + 5., text_y_centered(fy - 1.5, 17., 11.), 11., TEXT_SECONDARY, 0.88, false, false, None);
            lx += kw + 5. + aw + 14.;
        }
        [cx, y + 13., 2., 18.]
    }
}
#[test]
fn fuzzy_command_and_async_file_results() {
    let mut p = Palette::new(None);
    p.type_text("tsk");
    assert!(matches!(p.selected(0), Some(Run)));
    let mut p = Palette::new(Some("/tmp".into()));
    p.type_text("中文");
    assert!(p.selected(0).is_none());
    p.files(vec!["/tmp/中文.txt".into(), "/tmp/main.rs".into()]);
    assert!(matches!(p.selected(0), Some(Open(_))));
    p.step(1);
    assert_eq!(p.cursor, 0);
}

#[test]
fn direct_ssh_target_precedes_fuzzy_matches() {
    let mut p = Palette::new(None);
    p.hosts(vec!["dev-prod".into(), "dev2".into()]);
    p.type_text("dev");
    assert!(matches!(p.selected(0),Some(Connect(s)) if s=="dev"));
    assert!(matches!(p.selected(1),Some(Connect(s)) if s=="dev-prod"));
    p.begin_sessions("dev".into());
    let generation = p.id;
    p.sessions(Ok(vec!["build".into()]));
    assert!(matches!(p.selected(0),Some(Attach(s)) if s=="dev/build"));
    p.begin_sessions("other".into());
    assert_ne!(p.id, generation);
    assert!(p.selected(0).is_none());
}
