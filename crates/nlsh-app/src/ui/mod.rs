//! 图形界面。控制器处理输入与异步事件，绘制层读取状态并生成命中区域。
mod chrome;
pub mod cockpit;
pub mod controller;
mod desktop;
mod dock_status;
pub mod i18n;
mod menu;
pub mod motion;
mod notices;
mod panel_plan;
mod picker;
mod palette;
mod project_ui;
mod reorder;
pub(crate) mod settings;
pub mod sidebar;

pub use controller::{run_gui, AppRuntimeArgs};
