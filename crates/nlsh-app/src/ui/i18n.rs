//! 轻量级无锁国际化模块。默认跟随系统语言，未匹配时回退简体中文。
//! 扩展新语言时，只需为 `Locale` 增加变体并补齐 `t` / `tr` 分支。
use nlsh_core::{AgentActivity, AgentKind};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Locale {
    ZhCn = 0,
    EnUs = 1,
}

pub const LANG_IDS: &[&str] = &["auto", "zh-CN", "en-US"];

static ACTIVE_LOCALE: AtomicU8 = AtomicU8::new(Locale::ZhCn as u8);

pub fn detect_system_locale() -> Locale {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return parse_tag(trimmed).unwrap_or(Locale::ZhCn);
            }
        }
    }
    Locale::ZhCn
}

fn parse_tag(tag: &str) -> Option<Locale> {
    let low = tag.trim().to_ascii_lowercase();
    if low.is_empty() || low == "auto" {
        return None;
    }
    if low.starts_with("en") {
        Some(Locale::EnUs)
    } else if low.starts_with("zh") {
        Some(Locale::ZhCn)
    } else {
        None
    }
}

pub fn set_language(pref: &str) {
    let loc = match pref.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => detect_system_locale(),
        s => parse_tag(s).unwrap_or(Locale::ZhCn),
    };
    ACTIVE_LOCALE.store(loc as u8, Ordering::Relaxed);
}

#[inline]
pub fn locale() -> Locale {
    match ACTIVE_LOCALE.load(Ordering::Relaxed) {
        1 => Locale::EnUs,
        _ => Locale::ZhCn,
    }
}

#[inline]
pub fn is_en() -> bool {
    locale() == Locale::EnUs
}

pub fn lang_index(pref: &str) -> usize {
    let low = pref.trim().to_ascii_lowercase();
    if low.is_empty() || low == "auto" {
        0
    } else if low.starts_with("zh") {
        1
    } else if low.starts_with("en") {
        2
    } else {
        0
    }
}

pub fn lang_option_label(id: &str) -> &'static str {
    match id {
        "zh-CN" => "简体中文",
        "en-US" => "English",
        _ => t("跟随系统", "System"),
    }
}

#[inline]
pub fn t(zh: &'static str, en: &'static str) -> &'static str {
    match locale() {
        Locale::ZhCn => zh,
        Locale::EnUs => en,
    }
}

#[inline]
pub fn tr(zh: &str) -> &str {
    if !is_en() {
        return zh;
    }
    match zh {
        // 状态与动作
        "空闲" => "Idle",
        "待输入" => "Ready",
        "在线" => "Online",
        "运行中" => "Running",
        "思考中" => "Thinking",
        "工具运行" => "Tool",
        "等待输入" => "Waiting",
        "等待确认" => "Confirm",
        "出错" => "Error",
        "命令失败" => "Failed",
        "已退出" => "Exited",
        "成功" => "OK",
        "失败" => "Fail",
        "警告" => "Warn",
        "停止中" => "Stopping",
        "已停止" => "Stopped",
        "已完成" => "Done",
        "已忽略" => "Ignored",
        "已取消" => "Canceled",
        "待选择" => "Pick",
        "未执行" => "Skipped",
        "部分完成" => "Partial",
        "执行失败" => "Failed",
        "处理中" => "Working",
        // 菜单与快捷键动作
        "移动" => "Move",
        "选择" => "Select",
        "滚动" => "Scroll",
        "调整" => "Adjust",
        "切换" => "Switch",
        "多选" => "Select",
        "改名" => "Rename",
        "删除" => "Trash",
        "取消" => "Cancel",
        "确定" => "OK",
        "确认" => "Confirm",
        "返回" => "Back",
        "关闭" => "Close",
        "打开" => "Open",
        "保存" => "Save",
        "新建" => "New",
        "运行" => "Run",
        "输入" => "Input",
        "允许" => "Allow",
        "填入" => "Insert",
        "跳转" => "Jump",
        "差异" => "Diff",
        "筛选" => "Filter",
        "连接" => "Connect",
        "会话" => "Sessions",
        "发送" => "Send",
        "免打扰" => "Mute",
        "重命名" => "Rename",
        "新建工程" => "New project",
        "保存当前布局" => "Save layout",
        "下一个或上一个" => "Next / Prev",
        "悬浮新建" => "Float",
        "从终端打开堆叠新建" => "New stack",
        "返回列表" => "List",
        "下一项" => "Next",
        "模型行粘贴 GGUF 路径" => "Paste GGUF path",
        "展开/进入" => "Open",
        "上级目录" => "Parent",
        "收起/退回" => "Back",
        "全部收起" => "Collapse",
        "搜索" => "Search",
        "切换隐藏文件" => "Dotfiles",
        "刷新" => "Sync",
        "文件详情" => "Info",
        "交给当前面板" => "Path",
        "恢复" => "Restore",
        "新建终端" => "Shell",
        "清空标记" => "Clear",
        "删除当前项" => "Delete",
        "关闭其他" => "Others",
        "撤销布局" => "Undo",
        "重做布局" => "Redo",
        "暂存/取消暂存" => "Stage",
        "全屏差异" => "Full diff",
        "全部展开" => "Expand",
        "全部已读" => "Read all",
        "跳过" => "Skip",
        "分屏" => "Split",
        "放大" => "Zoom",
        "悬浮" => "Float",
        "隐藏" => "Hide",
        "分支" => "Fork",
        "交接" => "Handoff",
        "标记已读" => "Read",
        "删除通知" => "Dismiss",
        "清屏" => "Clear",
        "停止任务" => "Stop",
        "重启任务" => "Restart",
        "交给 Agent" => "Send",
        "停靠/浮窗" => "Dock",
        "关闭运行中心" => "Close",
        // 菜单短标签适配
        "最近使用" => "Recent",
        "默认构建" => "Default",
        // 撤销/重做标签
        "切换面板" => "switch pane",
        "调出面板" => "reveal pane",
        "新建面板" => "new pane",
        "关闭面板" => "close pane",
        "移动面板" => "move pane",
        "交换面板" => "swap panes",
        "布局" => "layout",
        "缩放" => "zoom",
        // Git 分组
        "冲突" => "Conflicts",
        "已暂存" => "Staged",
        "工作区" => "Changes",
        "未跟踪" => "Untracked",
        // 命令面板词条
        "模型设置" => "Model settings",
        "切换工程" => "Switch project",
        "查找面板" => "Switch pane",
        "浏览文件" => "File explorer",
        "Git 改动" => "Git changes",
        "运行与任务" => "Tasks & runner",
        "远程主机" => "Remote hosts",
        "通知中心" => "Notices",
        "放大或还原" => "Zoom / Unzoom",
        "悬浮或放回" => "Float / Dock",
        "外观与设置" => "Settings",
        // 设置错误
        "配置保存失败" => "Save failed",
        "模型加载失败" => "Model failed",
        _ => zh,
    }
}

pub fn activity_label(act: AgentActivity, agent: AgentKind) -> &'static str {
    match act {
        AgentActivity::Idle if agent.is_agent() => t("待输入", "Ready"),
        AgentActivity::Error if agent == AgentKind::Shell => t("命令失败", "Failed"),
        _ => tr(act.zh_label()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_parsing_and_translation() {
        let prev = locale();
        assert_eq!(parse_tag("en_US.UTF-8"), Some(Locale::EnUs));
        assert_eq!(parse_tag("en-GB"), Some(Locale::EnUs));
        assert_eq!(parse_tag("zh_CN.UTF-8"), Some(Locale::ZhCn));
        assert_eq!(parse_tag("auto"), None);

        set_language("en-US");
        assert!(is_en());
        assert_eq!(t("设置", "Settings"), "Settings");
        assert_eq!(tr("空闲"), "Idle");
        assert_eq!(activity_label(AgentActivity::Idle, AgentKind::Claude), "Ready");
        assert_eq!(activity_label(AgentActivity::Error, AgentKind::Shell), "Failed");
        assert_eq!(tr("自定义工程名"), "自定义工程名");

        set_language("zh-CN");
        assert!(!is_en());
        assert_eq!(t("设置", "Settings"), "设置");
        assert_eq!(tr("空闲"), "空闲");
        assert_eq!(activity_label(AgentActivity::Idle, AgentKind::Claude), "待输入");

        set_language(if prev == Locale::EnUs { "en-US" } else { "zh-CN" });
    }
}
