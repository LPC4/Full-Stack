use eframe::egui;

pub(super) const STACKED_HEADER_WIDTH: f32 = 700.0;
pub(super) const TOP_BAR_HEIGHT: f32 = 36.0;
pub(super) const STATUS_BAR_HEIGHT: f32 = 22.0;
pub(super) const ACTIVITY_RAIL_WIDTH: f32 = 46.0;

pub(super) const TOOL_WINDOW_DEFAULT: f32 = 280.0;
pub(super) const TOOL_WINDOW_MIN: f32 = 270.0;
pub(super) const TOOL_WINDOW_MAX: f32 = 460.0;
pub(super) const RESIZE_HIT_RADIUS: f32 = 6.0;

pub(super) const MACHINE_DOCK_DEFAULT: f32 = 260.0;
pub(super) const MACHINE_DOCK_MIN: f32 = 200.0;
pub(super) const MACHINE_DOCK_MAX: f32 = 420.0;

pub(super) const TERMINAL_DEFAULT_HEIGHT: f32 = 220.0;
pub(super) const TERMINAL_MIN_HEIGHT: f32 = 120.0;
pub(super) const TERMINAL_PAD_X: f32 = 12.0;
pub(super) const TERMINAL_PAD_Y: f32 = 8.0;

pub(super) const EDITOR_MIN: f32 = 260.0;
pub(super) const TAB_STRIP_HEIGHT: f32 = 28.0;
pub(super) const TAB_PAD_X: f32 = 12.0;
pub(super) const TOOLBAR_PAD_Y: f32 = 4.0;
pub(super) const TAB_ACCENT_HEIGHT: f32 = 2.0;
pub(super) const TAB_GLYPH_GAP: f32 = 8.0;
pub(super) const PANEL_TOP_PADDING: f32 = 8.0;
pub(super) const PANEL_HEADER_PAD_Y: f32 = 7.0;
// Item spacing already follows the header row; this tops it up to PAD_Y.
pub(super) const PANEL_HEADER_PAD_BOTTOM: f32 = 1.0;
// egui_dock insets its tab titles by 8, so panes start their content there too.
pub(super) const PANEL_INSET_X: f32 = 8.0;
pub(super) const ROW_HEIGHT: f32 = 20.0;
pub(super) const TREE_INDENT: f32 = 14.0;
pub(super) const SECTION_GAP: f32 = 6.0;
pub(super) const DOCK_SECTION_GAP: f32 = 10.0;
pub(super) const HAIRLINE_SIZE: f32 = 1.0;
pub(super) const CODE_PAD_X: f32 = 12.0;
pub(super) const GUTTER_GAP: f32 = 14.0;
pub(super) const ACTIVITY_ROW_HEIGHT: f32 = 40.0;
pub(super) const SEGMENT_PAD_X: f32 = 10.0;
// Lines a field's text and height up with the dropdowns beside it.
pub(super) const FIELD_MARGIN: egui::Margin = egui::Margin::symmetric(8, 4);
pub(super) const SEGMENT_HEIGHT: f32 = 24.0;
pub(super) const ACTION_GAP: f32 = 6.0;
pub(super) const ACTION_BUTTON_HEIGHT: f32 = 24.0;
pub(super) const LABEL_TEXT_SIZE: f32 = 12.0;
pub(super) const STATUS_TEXT_SIZE: f32 = 11.0;
pub(super) const STATUS_DOT_SIZE: f32 = 9.0;
