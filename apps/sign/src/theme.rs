//! Sign workspace proportions and the shared Linchpin visual policy.

use craft_ui_shell::runtime::env::Env;
use linchpin_workspace::Shell;

pub use linchpin_theme::{LinchpinTheme, color};

/// Fixed workspace proportions from the approved prototype, scaled with the active body type.
/// These are concrete Linchpin presentation metrics, not a configurable layout framework.
#[derive(Clone, Copy)]
pub struct WorkspaceMetrics {
    /// Expanded Request column width.
    pub request_width: f32,
    /// Expanded field-tools column width.
    pub tools_width: f32,
    /// Collapsed supporting rail width.
    pub rail_width: f32,
    /// Supporting column header height.
    pub panel_header_height: f32,
    /// Supporting body inset (horizontal, vertical).
    pub body_padding: egui::Vec2,
    /// Document identity/status header height.
    pub document_bar_height: f32,
    /// Application context and global action row height.
    pub header_height: f32,
}

impl WorkspaceMetrics {
    /// Resolves prototype proportions from the current Craft type and control scale.
    pub fn of(ui: &egui::Ui) -> Self {
        let shell = Shell::of(ui);
        let type_scale = Env::of(ui).tokens.typography.body.size / 16.0;
        Self {
            request_width: shell.start_width,
            tools_width: shell.end_width,
            rail_width: shell.rail_width,
            panel_header_height: shell.header_height,
            body_padding: shell.body_padding,
            document_bar_height: 67.0 * type_scale,
            header_height: 56.0 * type_scale,
        }
    }
}
