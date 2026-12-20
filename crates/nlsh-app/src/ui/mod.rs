pub mod cockpit;
pub mod controller;
pub mod motion;
mod panel_commands;
mod picker;
pub mod sidebar;

pub use controller::{run_gui, AppRuntimeArgs};
mod git;
mod notices;
mod explorer;
mod file_ops;
mod reorder;
mod panel_plan;
mod project_ui;
pub(crate) mod settings;
mod menu;
mod chrome;
mod dock_status;
