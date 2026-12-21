mod floating;
pub use floating::FloatingLayer;
mod history;
mod presets;
pub use presets::Preset;
mod project;
pub mod registry;
pub mod tree;

pub use registry::{PaneRecord, PaneRegistry};
pub use tree::{DividerInfo, LayoutNode, LayoutSnapshot, LayoutTree, StackBarInfo, UiOutcome};
