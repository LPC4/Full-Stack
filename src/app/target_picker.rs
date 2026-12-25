//! The run target selector shared by the top bar and the Run panel.

use super::{BuildRef, FullStackApp, RunConfig, Tool, metrics};
use crate::ui::theme;
use eframe::egui;

const POPUP_WIDTH: f32 = 380.0;
const LIST_HEIGHT: f32 = 340.0;
// Room for the search field, the footer and the bars around the popup.
const LIST_CLEARANCE: f32 = 160.0;

impl FullStackApp {
    pub(super) fn config_selector(&mut self, ui: &mut egui::Ui, width: f32) {
        if self.configs().is_empty() {
            ui.label(theme::label("no run configs"));
            return;
        }
        let selected = self
            .selected_config()
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "select".to_owned());
        let mut choice = None;
        let mut open = false;
        ui.allocate_ui_with_layout(
            egui::vec2(width, metrics::SEGMENT_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let button = ui.add(
                    egui::Button::new(theme::ui(&selected, theme::TEXT))
                        .right_text(theme::ui(theme::icons::CARET_DOWN, theme::TEXT))
                        .truncate()
                        .min_size(egui::vec2(width, metrics::SEGMENT_HEIGHT)),
                );
                button.widget_info(|| {
                    let mut info = egui::WidgetInfo::new(egui::WidgetType::ComboBox);
                    info.current_text_value = Some(selected.clone());
                    info
                });
                let popup = egui::Popup::menu(&button)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        choice = self.target_list(ui);
                        if choice.is_some() {
                            ui.close();
                        }
                    });
                open = popup.is_some();
                button.on_hover_text(selected);
            },
        );
        if !open {
            self.target_filter = None;
        }
        match choice {
            Some(Choice::Target(index)) => self.request_config(index),
            Some(Choice::Edit) => {
                self.settings_open = false;
                self.layout.compact_tool_open = true;
                self.tool = Tool::Run;
            }
            None => {}
        }
    }

    fn target_list(&mut self, ui: &mut egui::Ui) -> Option<Choice> {
        let widest = ui.ctx().content_rect().width() - 32.0;
        ui.set_min_width(POPUP_WIDTH.min(widest));
        ui.set_max_width(widest);
        let opened = self.target_filter.is_none();
        let filter = self.target_filter.get_or_insert_default();
        let field = ui.add(
            egui::TextEdit::singleline(filter)
                .margin(metrics::FIELD_MARGIN)
                .id_salt("target_filter")
                .hint_text(theme::ui("Find a target", theme::TEXT_FAINT))
                .font(egui::TextStyle::Monospace)
                .desired_width(f32::INFINITY),
        );
        if opened {
            field.request_focus();
        }
        let query = filter.clone();
        let submitted = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(metrics::SECTION_GAP);

        let mut choice = None;
        let open_file = self
            .active_path()
            .and_then(|path| self.config_index_for_path(&path))
            .filter(|index| *index != self.selected_config);
        if query.is_empty()
            && let Some(index) = open_file
        {
            ui.label(theme::label("Open file"));
            if self.target_row(ui, index).clicked() {
                choice = Some(Choice::Target(index));
            }
            ui.add_space(metrics::SECTION_GAP);
            ui.label(theme::label("All targets"));
        }
        let matches = matching_targets(self.configs(), &query);
        if matches.is_empty() {
            ui.label(theme::ui("No matching targets", theme::TEXT_DIM));
        }
        // A popup remembers its last size, so without a minimum a filtered list never regrows.
        let height = LIST_HEIGHT.min(ui.ctx().content_rect().height() - LIST_CLEARANCE);
        egui::ScrollArea::vertical()
            .max_height(height)
            .min_scrolled_height(height)
            .show(ui, |ui| {
                for &index in &matches {
                    if self.target_row(ui, index).clicked() {
                        choice = Some(Choice::Target(index));
                    }
                }
            });
        if submitted && let Some(&first) = matches.first() {
            choice = Some(Choice::Target(first));
        }
        ui.separator();
        if ui
            .button(theme::ui("Edit configurations", theme::TEXT))
            .clicked()
        {
            choice = Some(Choice::Edit);
        }
        choice
    }

    fn target_row(&self, ui: &mut egui::Ui, index: usize) -> egui::Response {
        let config = &self.configs()[index];
        let source = build_path(config);
        let mut text = egui::text::LayoutJob::default();
        for (part, color) in [
            (config.name.as_str(), theme::TEXT),
            ("  ", theme::TEXT),
            (source, theme::TEXT_FAINT),
        ] {
            let format = egui::TextFormat::simple(theme::ui_font(), color);
            text.append(part, 0.0, format);
        }
        let row = egui::Button::selectable(index == self.selected_config, text)
            .truncate()
            .min_size(egui::vec2(ui.available_width(), metrics::ROW_HEIGHT));
        let response = ui.add(row);
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                true,
                index == self.selected_config,
                &config.name,
            )
        });
        response.on_hover_text(source)
    }

    // Names what a launch button would act on, and warns when that is not the open file.
    // Reads manifests, so call it only while the hint shows.
    pub(super) fn launch_hint(&self, ui: &mut egui::Ui, action: &str) {
        ui.label(theme::ui(action, theme::TEXT));
        let Some(config) = self.selected_config() else {
            ui.label(theme::ui("Choose a target first.", theme::TEXT_DIM));
            return;
        };
        ui.label(theme::ui(&config.name, theme::TEXT_DIM));
        if let Some(root) = self.config_root(config) {
            ui.label(theme::ui(root.as_str(), theme::TEXT_DIM));
        }
        let open_file = self
            .active_path()
            .and_then(|path| self.config_index_for_path(&path));
        if open_file.is_some_and(|index| index != self.selected_config) {
            let warning = "The open file belongs to another target.";
            ui.label(theme::ui(warning, theme::WARNING));
        }
    }
}

enum Choice {
    Target(usize),
    Edit,
}

fn build_path(config: &RunConfig) -> &str {
    match &config.build {
        BuildRef::Manifest(path) => path.as_str(),
        BuildRef::SourceWithDefaults { root, .. } => root.as_str(),
    }
}

/// Targets whose name or path contains every word of the query, name matches first.
fn matching_targets(configs: &[RunConfig], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let has_words = |text: &str| {
        let text = text.to_lowercase();
        words.iter().all(|word| text.contains(word))
    };
    let mut matches: Vec<(bool, usize)> = configs
        .iter()
        .enumerate()
        .filter(|(_, config)| has_words(&format!("{} {}", config.name, build_path(config))))
        .map(|(index, config)| (!has_words(&config.name), index))
        .collect();
    matches.sort_unstable();
    matches.into_iter().map(|(_, index)| index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use full_stack::workspace::VPath;

    #[test]
    fn target_search_matches_words_in_names_and_paths() {
        let config = |name: &str, path: &str| {
            RunConfig::hosted(name.to_owned(), VPath::parse(path).expect("path"))
        };
        let configs = [
            config("Kernel boot", "kernel/kernel.build"),
            config("02: sum an array", "02_array_sum/array_sum.build"),
            config("Shell", "user/array/shell.build"),
        ];
        assert_eq!(matching_targets(&configs, ""), [0, 1, 2]);
        assert_eq!(matching_targets(&configs, "ARRAY"), [1, 2]);
        assert_eq!(matching_targets(&configs, "array sum"), [1]);
        assert!(matching_targets(&configs, "missing").is_empty());
    }
}
