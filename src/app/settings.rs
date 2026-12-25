//! User-level IDE settings: appearance, editor, terminal, machine, and startup
//! behavior. App-global (follows the user via eframe storage), not per-workspace.

use super::{FullStackApp, chrome, metrics};
use crate::ui::theme;
use eframe::egui;
use serde::{Deserialize, Serialize};

pub(crate) const APP_KEY: &str = "full_stack_settings";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum ZoomLevel {
    Small,
    #[default]
    Medium,
    Large,
    ExtraLarge,
}

impl ZoomLevel {
    pub(crate) const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::ExtraLarge];

    pub(crate) fn factor(self) -> f32 {
        match self {
            Self::Small => 0.9,
            Self::Medium => 1.0,
            Self::Large => 1.15,
            Self::ExtraLarge => 1.3,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Small => "S",
            Self::Medium => "M",
            Self::Large => "L",
            Self::ExtraLarge => "XL",
        }
    }
}

// Matches egui's default Monospace size so a fresh profile renders identically.
pub(crate) const DEFAULT_MONO_SIZE: f32 = 12.0;

const SETTINGS_MAX_WIDTH: f32 = 620.0;
const SETTINGS_INSET_X: f32 = 28.0;

// Every field is #[serde(default)] so older and newer profiles load forward-compatibly.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub(crate) struct AppSettings {
    // Appearance
    pub(crate) ui_zoom: ZoomLevel,
    pub(crate) editor_font_size: f32,
    pub(crate) current_line_highlight: bool,
    // Editor
    pub(crate) check_on_save: bool,
    pub(crate) check_on_idle: bool,
    pub(crate) save_all_before_run: bool,
    pub(crate) confirm_discard_on_close: bool,
    // Terminal
    pub(crate) open_terminal_on_run: bool,
    pub(crate) focus_machine_console_on_run: bool,
    // Machine / debugger
    pub(crate) default_steps_per_frame: u64,
    pub(crate) frame_budget_ms: u64,
    pub(crate) restart_reuses_build: bool,
    pub(crate) persist_breakpoints: bool,
    // Startup (native only)
    pub(crate) reopen_last_workspace: bool,
    pub(crate) last_workspace: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            ui_zoom: ZoomLevel::Medium,
            editor_font_size: DEFAULT_MONO_SIZE,
            current_line_highlight: true,
            check_on_save: true,
            check_on_idle: true,
            save_all_before_run: true,
            confirm_discard_on_close: false,
            open_terminal_on_run: true,
            focus_machine_console_on_run: true,
            default_steps_per_frame: 200_000,
            frame_budget_ms: 6,
            restart_reuses_build: true,
            persist_breakpoints: true,
            reopen_last_workspace: false,
            last_workspace: None,
        }
    }
}

impl AppSettings {
    // Idempotent; call only when settings change to avoid re-layout churn.
    pub(crate) fn apply(&self, ctx: &egui::Context) {
        ctx.set_zoom_factor(self.ui_zoom.factor());
        let mut style = (*ctx.global_style()).clone();
        if let Some(font) = style.text_styles.get_mut(&egui::TextStyle::Monospace) {
            font.size = self.editor_font_size.clamp(8.0, 24.0);
        }
        ctx.set_global_style(style);
    }
}

impl FullStackApp {
    pub(super) fn settings_page(&mut self, ui: &mut egui::Ui) {
        let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
        egui::Frame::new().fill(theme::CHROME).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(metrics::TAB_STRIP_HEIGHT);
                ui.add_space(metrics::PANEL_INSET_X);
                ui.label(
                    egui::RichText::new("Settings")
                        .font(theme::strong_font(theme::UI_TEXT_SIZE))
                        .color(theme::TEXT_STRONG),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(metrics::PANEL_INSET_X);
                    if ui
                        .button("Done")
                        .on_hover_text("Close settings (Esc)")
                        .clicked()
                    {
                        self.settings_open = false;
                    }
                });
            });
        });
        chrome::hairline(ui);
        ui.spacing_mut().item_spacing.y = spacing;
        let mut s = self.settings.clone();
        let defaults = AppSettings::default();
        let mut nav = std::mem::take(&mut self.settings_section);
        let page = ui.available_rect_before_wrap();
        if page.width() >= SETTINGS_MAX_WIDTH + 2.0 * (SECTION_LIST_WIDTH + SETTINGS_INSET_X) {
            let list = egui::Rect::from_min_size(
                page.min + egui::vec2(metrics::PANEL_INSET_X, SECTION_TOP_GAP),
                egui::vec2(SECTION_LIST_WIDTH, page.height() - SECTION_TOP_GAP),
            );
            let mut side = ui.new_child(egui::UiBuilder::new().max_rect(list));
            nav.links(&mut side);
        } else {
            ui.add_space(metrics::PANEL_HEADER_PAD_Y);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(metrics::PANEL_INSET_X);
                nav.links(ui);
            });
            ui.add_space(metrics::PANEL_HEADER_PAD_BOTTOM);
            chrome::hairline_soft(ui);
        }
        nav.current = SECTIONS[0];
        egui::ScrollArea::vertical()
            .id_salt("settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // A capped, centered reading column; full-width rows are unscannable.
                let column = SETTINGS_MAX_WIDTH.min(ui.available_width() - 2.0 * SETTINGS_INSET_X);
                let inset = SETTINGS_INSET_X.max((ui.available_width() - column) / 2.0);
                ui.horizontal(|ui| {
                    ui.add_space(inset);
                    ui.vertical(|ui| {
                        ui.set_max_width(column.max(0.0));
                        if section_title(ui, &mut nav, "Appearance") {
                            s.ui_zoom = defaults.ui_zoom;
                            s.editor_font_size = defaults.editor_font_size;
                            s.current_line_highlight = defaults.current_line_highlight;
                        }
                        selector_row(ui, "UI scale", "Overall interface zoom.", &mut s.ui_zoom);
                        number_row(
                            ui,
                            "Editor font size",
                            "Monospace size across code, terminal, and machine views.",
                            &mut s.editor_font_size,
                        );
                        toggle_row(
                            ui,
                            "Current-line highlight",
                            "Shade the line the cursor sits on.",
                            &mut s.current_line_highlight,
                        );

                        if section_title(ui, &mut nav, "Editor") {
                            s.check_on_save = defaults.check_on_save;
                            s.check_on_idle = defaults.check_on_idle;
                            s.save_all_before_run = defaults.save_all_before_run;
                            s.confirm_discard_on_close = defaults.confirm_discard_on_close;
                        }
                        toggle_row(
                            ui,
                            "Check on save",
                            "Recompile and show diagnostics each time you save.",
                            &mut s.check_on_save,
                        );
                        toggle_row(
                            ui,
                            "Check while typing",
                            "Recompile after a pause in typing, before you save.",
                            &mut s.check_on_idle,
                        );
                        toggle_row(
                            ui,
                            "Save all before run",
                            "Write unsaved edits before a build or run.",
                            &mut s.save_all_before_run,
                        );
                        toggle_row(
                            ui,
                            "Confirm dirty tab close",
                            "Ask before discarding unsaved changes from a tab.",
                            &mut s.confirm_discard_on_close,
                        );

                        if section_title(ui, &mut nav, "Terminal") {
                            s.open_terminal_on_run = defaults.open_terminal_on_run;
                            s.focus_machine_console_on_run = defaults.focus_machine_console_on_run;
                        }
                        toggle_row(
                            ui,
                            "Open terminal on run",
                            "Show the bottom terminal when a run starts.",
                            &mut s.open_terminal_on_run,
                        );
                        toggle_row(
                            ui,
                            "Focus machine console",
                            "Route keyboard input to the guest console after launch.",
                            &mut s.focus_machine_console_on_run,
                        );

                        if section_title(ui, &mut nav, "Machine") {
                            s.default_steps_per_frame = defaults.default_steps_per_frame;
                            s.frame_budget_ms = defaults.frame_budget_ms;
                            s.restart_reuses_build = defaults.restart_reuses_build;
                            s.persist_breakpoints = defaults.persist_breakpoints;
                        }
                        u64_row(
                            ui,
                            "Default steps per frame",
                            "Fallback step budget when the run config does not override it.",
                            &mut s.default_steps_per_frame,
                            1..=5_000_000,
                            10_000.0,
                            "",
                        );
                        u64_row(
                            ui,
                            "Frame budget",
                            "Maximum VM drive time per UI frame.",
                            &mut s.frame_budget_ms,
                            1..=32,
                            1.0,
                            " ms",
                        );
                        toggle_row(
                            ui,
                            "Reuse build on restart",
                            "Restart from cached artifacts while sources are unchanged.",
                            &mut s.restart_reuses_build,
                        );
                        toggle_row(
                            ui,
                            "Persist breakpoints",
                            "Write debugger breakpoints back to the selected run config.",
                            &mut s.persist_breakpoints,
                        );

                        // Reopening a folder is native-only; wasm keeps the bundle.
                        if !cfg!(target_arch = "wasm32") {
                            if section_title(ui, &mut nav, "Startup") {
                                s.reopen_last_workspace = defaults.reopen_last_workspace;
                            }
                            let hint = match &s.last_workspace {
                                Some(path) => format!("Last opened: {path}"),
                                None => "No folder opened yet.".to_owned(),
                            };
                            toggle_row(
                                ui,
                                "Reopen last workspace",
                                &hint,
                                &mut s.reopen_last_workspace,
                            );
                        }

                        section_reference(ui, &mut nav, "Shortcuts");
                        for (keys, desc) in SHORTCUTS {
                            shortcut_row(ui, keys, desc);
                        }
                        ui.add_space(metrics::SECTION_GAP);
                        // Room for the last section to reach the top of the page.
                        ui.add_space(ui.clip_rect().height() * 0.6);
                    });
                });
            });
        self.settings_section = nav;

        if s != self.settings {
            let appearance_changed = s.ui_zoom != self.settings.ui_zoom
                || s.editor_font_size != self.settings.editor_font_size;
            self.settings = s;
            if appearance_changed {
                self.settings.apply(ui.ctx());
            }
        }
    }
}

impl FullStackApp {
    // Closing Settings hands the keyboard back to whatever it covered.
    pub(super) fn track_settings_focus(
        &mut self,
        ctx: &egui::Context,
        were_open: bool,
        focused: Option<egui::Id>,
    ) {
        if self.settings_open && !were_open {
            self.settings_return = focused;
        } else if !self.settings_open
            && were_open
            && let Some(id) = self.settings_return.take()
        {
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
    }
}

const SECTIONS: &[&str] = &[
    "Appearance",
    "Editor",
    "Terminal",
    "Machine",
    #[cfg(not(target_arch = "wasm32"))]
    "Startup",
    "Shortcuts",
];
const SECTION_LIST_WIDTH: f32 = 120.0;

#[derive(Default)]
pub(crate) struct SectionNav {
    // The section at the top of the page, as of the last frame.
    current: &'static str,
    target: Option<&'static str>,
}

impl SectionNav {
    fn links(&mut self, ui: &mut egui::Ui) {
        for &section in SECTIONS {
            let current = self.current == section;
            let color = if current {
                theme::TEXT_STRONG
            } else {
                theme::TEXT_DIM
            };
            let link = ui.selectable_label(current, theme::ui(section, color));
            link.widget_info(|| {
                let name = format!("{section} settings");
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, current, name)
            });
            if link.clicked() {
                self.target = Some(section);
            }
        }
    }

    // Called where a heading is about to be laid out.
    fn heading(&mut self, ui: &egui::Ui, title: &'static str) {
        if self.target == Some(title) {
            self.target = None;
            ui.scroll_to_cursor_animation(
                Some(egui::Align::TOP),
                egui::style::ScrollAnimation::none(),
            );
            self.current = title;
            ui.ctx().request_repaint();
        } else if ui.cursor().top() <= ui.clip_rect().top() + SECTION_TOP_GAP {
            self.current = title;
        }
    }
}

// `command` maps to Ctrl on Windows/Linux and Cmd on macOS.
const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+S", "Save the active file"),
    ("Ctrl+Shift+S", "Save all files"),
    ("Ctrl+B", "Build the selected config"),
    ("Ctrl+R", "Run the selected config"),
    ("F5", "Resume, or run when idle"),
    ("Shift+F5", "Stop the session; debug launch when idle"),
    ("Ctrl+F5", "Restart the session"),
    ("F6", "Pause"),
    ("F9", "Toggle a breakpoint on the caret line"),
    ("[ and ]", "Previous and next inspected location"),
    ("F10", "Step (line/instruction/cycle per the dock unit)"),
    ("F11", "Step into"),
    ("Shift+F11", "Step out"),
    ("Ctrl+P", "Quick open a file"),
    ("Ctrl+F", "Find in the active file"),
    ("Ctrl+Shift+F", "Find across the workspace"),
    ("Ctrl+J", "Toggle the terminal"),
    ("Ctrl+W", "Close the active tab"),
    ("Ctrl+,", "Open settings"),
];

const SECTION_TOP_GAP: f32 = 22.0;

fn section_heading(title: &str) -> egui::RichText {
    egui::RichText::new(title)
        .font(theme::strong_font(theme::UI_TEXT_SIZE))
        .color(theme::TEXT_STRONG)
}

fn section_reference(ui: &mut egui::Ui, nav: &mut SectionNav, title: &'static str) {
    nav.heading(ui, title);
    ui.add_space(SECTION_TOP_GAP);
    ui.label(section_heading(title));
    ui.add_space(metrics::SECTION_GAP - 2.0);
    chrome::hairline_soft(ui);
}

fn shortcut_row(ui: &mut egui::Ui, keys: &str, desc: &str) {
    ui.add_space(metrics::SECTION_GAP);
    ui.horizontal(|ui| {
        ui.label(theme::mono(keys, metrics::LABEL_TEXT_SIZE, theme::TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(theme::ui(desc, theme::TEXT_DIM));
        });
    });
}

fn section_title(ui: &mut egui::Ui, nav: &mut SectionNav, title: &'static str) -> bool {
    nav.heading(ui, title);
    ui.add_space(SECTION_TOP_GAP);
    let mut reset = false;
    ui.horizontal(|ui| {
        ui.label(section_heading(title));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(egui::Button::new(theme::ui("Reset", theme::TEXT_DIM)).frame(false))
                .on_hover_text("restore this section to defaults")
                .clicked()
            {
                reset = true;
            }
        });
    });
    ui.add_space(metrics::SECTION_GAP - 2.0);
    chrome::hairline_soft(ui);
    reset
}

fn setting_row(ui: &mut egui::Ui, label: &str, hint: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(metrics::DOCK_SECTION_GAP);
    let stacked = ui.available_width() < 440.0;
    let labels = |ui: &mut egui::Ui| {
        ui.label(theme::ui(label, theme::TEXT));
        ui.label(theme::ui(hint, theme::TEXT_DIM));
    };
    if stacked {
        labels(ui);
        ui.horizontal(control);
    } else {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - 144.0);
                labels(ui);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
        });
    }
}

fn toggle_row(ui: &mut egui::Ui, label: &str, hint: &str, value: &mut bool) {
    setting_row(ui, label, hint, |ui| {
        if chrome::segmented(ui, &["Off", "On"], usize::from(*value)).is_some() {
            *value = !*value;
        }
    });
}

fn number_row(ui: &mut egui::Ui, label: &str, hint: &str, value: &mut f32) {
    setting_row(ui, label, hint, |ui| {
        ui.add(
            egui::DragValue::new(value)
                .range(8.0..=24.0)
                .speed(0.25)
                .suffix(" px"),
        );
    });
}

fn u64_row(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    value: &mut u64,
    range: std::ops::RangeInclusive<u64>,
    speed: f64,
    suffix: &str,
) {
    setting_row(ui, label, hint, |ui| {
        ui.add(
            egui::DragValue::new(value)
                .range(range)
                .speed(speed)
                .suffix(suffix),
        );
    });
}

fn selector_row(ui: &mut egui::Ui, label: &str, hint: &str, value: &mut ZoomLevel) {
    setting_row(ui, label, hint, |ui| {
        let labels: Vec<&str> = ZoomLevel::ALL.iter().map(|z| z.label()).collect();
        let selected = ZoomLevel::ALL.iter().position(|z| z == value).unwrap_or(1);
        if let Some(next) = chrome::segmented(ui, &labels, selected) {
            *value = ZoomLevel::ALL[next];
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_preserves_todays_behavior() {
        let s = AppSettings::default();
        assert_eq!(s.ui_zoom, ZoomLevel::Medium);
        assert_eq!(s.ui_zoom.factor(), 1.0);
        assert_eq!(s.editor_font_size, DEFAULT_MONO_SIZE);
        assert!(s.current_line_highlight);
        assert!(s.check_on_save);
        assert!(s.check_on_idle);
        assert!(s.save_all_before_run);
        assert!(!s.confirm_discard_on_close);
        assert!(s.open_terminal_on_run);
        assert_eq!(s.default_steps_per_frame, 200_000);
        assert_eq!(s.frame_budget_ms, 6);
        assert!(s.restart_reuses_build);
        assert!(s.persist_breakpoints);
        assert!(!s.reopen_last_workspace);
    }

    #[test]
    fn serde_round_trips() {
        let s = AppSettings {
            ui_zoom: ZoomLevel::Large,
            check_on_save: false,
            frame_budget_ms: 12,
            ..AppSettings::default()
        };
        let text = serde_json::to_string(&s).expect("serialize");
        let back: AppSettings = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(s, back);
    }

    #[test]
    fn missing_fields_default_and_unknown_ignored() {
        // Only one field set; everything else must fall back to Default, and an
        // unknown key must be ignored rather than failing the load.
        let json = r#"{ "check_on_save": false, "future_setting": 42 }"#;
        let s: AppSettings = serde_json::from_str(json).expect("deserialize partial");
        assert!(!s.check_on_save);
        assert_eq!(s.ui_zoom, ZoomLevel::Medium);
        assert_eq!(s.frame_budget_ms, 6);
    }
}
