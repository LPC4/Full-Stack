use super::{FullStackApp, metrics};
use crate::ui::theme;
use eframe::egui;

impl FullStackApp {
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        let (errors, warnings) = self
            .stage_cache
            .as_ref()
            .map(|cache| super::diagnostics::count_levels(&cache.result.diagnostics))
            .unwrap_or((0, 0));
        ui.horizontal_centered(|ui| {
            ui.add_space(metrics::PANEL_TOP_PADDING);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(metrics::PANEL_INSET_X);
                let color = if self.terminal_visible() {
                    theme::ELECTRIC
                } else {
                    theme::TEXT_DIM
                };
                let switch = ui.add(
                    egui::Button::new(theme::ui(
                        format!("{} Terminal", theme::icons::TERMINAL),
                        color,
                    ))
                    .frame(false),
                );
                if switch.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if switch.clicked() {
                    self.set_terminal_visible(!self.terminal_visible());
                }

                if let Some((line, col)) = self.cursor_pos {
                    ui.label(theme::mono(
                        format!("{line}:{col}"),
                        metrics::STATUS_TEXT_SIZE,
                        theme::TEXT_DIM,
                    ));
                }

                self.diagnostics_chip(ui, errors, warnings);

                // Unsaved-count chip; clicking it saves everything (Cmd+Shift+S).
                let dirty = self.workspace.dirty_documents().count();
                if dirty > 0 {
                    let chip = ui.add(
                        egui::Button::new(theme::ui(
                            format!("\u{25CF} {dirty} unsaved"),
                            theme::WARNING,
                        ))
                        .frame(false),
                    );
                    if chip.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if chip
                        .on_hover_text(theme::ui("Save all", theme::TEXT))
                        .clicked()
                    {
                        self.save_all_documents();
                    }
                }
                if let Some(message) = &self.status_message {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(theme::ui(message, theme::TEXT_DIM)).truncate())
                            .on_hover_text(message);
                    });
                }
            });
        });
    }

    fn diagnostics_chip(&mut self, ui: &mut egui::Ui, errors: usize, warnings: usize) {
        if errors + warnings == 0 {
            return;
        }
        let text = match (errors, warnings) {
            (0, w) => format!(
                "\u{25B2} {}",
                super::diagnostics::tally(w as u64, "warning")
            ),
            (e, 0) => format!("\u{25B2} {}", super::diagnostics::tally(e as u64, "error")),
            (e, w) => format!(
                "\u{25B2} {} \u{00B7} {}",
                super::diagnostics::tally(e as u64, "error"),
                super::diagnostics::tally(w as u64, "warning")
            ),
        };
        let color = if errors > 0 {
            theme::DANGER
        } else {
            theme::WARNING
        };
        let chip = ui.add(egui::Button::new(theme::ui(text, color)).frame(false));
        if chip.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if chip
            .on_hover_text(theme::ui("Show problems", theme::TEXT))
            .clicked()
        {
            self.set_terminal_visible(true);
            self.terminal.set_active_problems();
        }
    }
}
