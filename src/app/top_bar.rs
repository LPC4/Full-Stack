use super::{FullStackApp, WorkspacePreset, metrics};
use crate::ui::theme;
use crate::ui::theme::icons;
use eframe::egui;
use full_stack::session::MachineState;

const TOP_BAR_CONTROL_HEIGHT: f32 = 24.0;

impl FullStackApp {
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, now: f64) {
        let narrow = ui.available_width() < metrics::STACKED_HEADER_WIDTH;
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
        ui.horizontal(|ui| {
            ui.set_height(metrics::TOP_BAR_HEIGHT);
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new("Full-Stack")
                    .strong()
                    .size(15.0)
                    .color(theme::TEXT),
            );
            ui.add_space(6.0);
            #[cfg(target_arch = "wasm32")]
            if ui
                .add(
                    egui::Button::new(theme::mono("Guide", 13.0, theme::TEXT_DIM))
                        .frame_when_inactive(false),
                )
                .on_hover_text("Open the Full-Stack Guide in a new tab")
                .clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab("guide/"));
            }
            super::chrome::view_tab(ui, "IDE", true);
            ui.add_space(6.0);
            self.open_folder_menu(ui);
            if !narrow {
                self.session_bar(ui, now);
            }
        });
        if narrow {
            ui.horizontal(|ui| {
                ui.set_height(metrics::TOP_BAR_HEIGHT);
                self.session_bar(ui, now);
            });
        }
    }

    fn session_bar(&mut self, ui: &mut egui::Ui, now: f64) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().interact_size.y = TOP_BAR_CONTROL_HEIGHT;
            ui.add_space(metrics::SECTION_GAP);
            let alive = self.machine_alive();
            let compact = ui.available_width() < 590.0;
            if alive {
                self.session_transport(ui, now, compact);
            } else {
                self.launch_controls(ui, now);
            }
            if alive && self.config_has_screen() {
                ui.menu_button("Views", |ui| {
                    if ui.button("Show screen").clicked() {
                        self.screen_visible = Some(true);
                        ui.close();
                    }
                });
            }
            self.config_selector(ui);
        });
    }

    fn open_folder_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(
            theme::mono("Files", metrics::STATUS_TEXT_SIZE, theme::TEXT),
            |ui| {
                if menu_item(ui, "demo workspace")
                    .on_hover_text("Kernel, stdlib, user tools, and examples")
                    .clicked()
                {
                    self.open_workspace_preset(WorkspacePreset::Demo);
                }
                if menu_item(ui, "lessons")
                    .on_hover_text("The lessons from the written guide, one folder each")
                    .clicked()
                {
                    self.open_workspace_preset(WorkspacePreset::Lessons);
                }
                #[cfg(not(target_arch = "wasm32"))]
                if menu_item(ui, "browse...").clicked()
                    && !self.block_open_folder_for_dirty_documents()
                    && let Some(folder) = rfd::FileDialog::new().pick_folder()
                {
                    self.open_native_workspace_folder(&folder);
                }
            },
        )
        .response
        .on_hover_text("Open a workspace folder");
    }

    fn launch_controls(&mut self, ui: &mut egui::Ui, now: f64) {
        if action_button(ui, &format!("{} Build", icons::BUILD), theme::TEXT)
            .on_hover_text("Build (Ctrl+B)")
            .clicked()
        {
            self.build_selected_config(now);
        }
        if action_button(ui, &format!("{} Debug", icons::DEBUG), theme::TEXT)
            .on_hover_text("Run paused at entry (Shift+F5)")
            .clicked()
        {
            self.debug_selected_config(now);
        }
        if action_button(ui, &format!("{} Run", icons::RUN), theme::ELECTRIC)
            .on_hover_text("Run (Ctrl+R / F5)")
            .clicked()
        {
            self.run_selected_config(now);
        }
    }

    fn session_transport(&mut self, ui: &mut egui::Ui, now: f64, compact: bool) {
        let paused = self
            .live
            .as_ref()
            .is_some_and(|live| live.state == MachineState::Paused);
        if action_button(ui, &format!("{} Stop", icons::STOP), theme::DANGER)
            .on_hover_text("Stop the session (Shift+F5)")
            .clicked()
        {
            self.stop_live_machine();
        }
        if compact {
            if icon_button(ui, icons::RESTART, "Restart (Ctrl+F5)", false).clicked() {
                self.restart_selected_config(now);
            }
        } else if action_button(ui, &format!("{} Restart", icons::RESTART), theme::TEXT)
            .on_hover_text("Restart (Ctrl+F5)")
            .clicked()
        {
            self.restart_selected_config(now);
        }
        ui.add_enabled_ui(paused, |ui| {
            if compact {
                ui.menu_button("Step", |ui| {
                    if ui.button("Step over (F10)").clicked() {
                        self.step_selected_live_machine();
                        ui.close();
                    }
                    if ui.button("Step into (F11)").clicked() {
                        self.step_into_selected_live_machine();
                        ui.close();
                    }
                    if ui.button("Step out (Shift+F11)").clicked()
                        && let Some(live) = &mut self.live
                    {
                        live.step_out();
                        ui.close();
                    }
                });
            } else {
                self.step_buttons(ui, paused);
            }
        })
        .response
        .on_disabled_hover_text("Pause to step");
        let (icon, verb, hint) = if paused {
            (icons::RUN, "Resume", "Resume (F5)")
        } else {
            (icons::PAUSE, "Pause", "Pause (F6)")
        };
        if action_button(ui, &format!("{icon} {verb}"), theme::ELECTRIC)
            .on_hover_text(hint)
            .clicked()
            && let Some(live) = &mut self.live
        {
            if paused {
                live.resume();
            } else {
                live.pause();
            }
        }
    }

    fn step_buttons(&mut self, ui: &mut egui::Ui, paused: bool) {
        if icon_button(ui, icons::STEP_OUT, "Step out (Shift+F11)", !paused).clicked()
            && let Some(live) = &mut self.live
        {
            live.step_out();
        }
        if icon_button(ui, icons::STEP_IN, "Step into (F11)", !paused).clicked() {
            self.step_into_selected_live_machine();
        }
        let step_tip = match self.step_unit {
            super::machine_dock::StepUnit::Line => "Step over source line (F10)",
            super::machine_dock::StepUnit::Instruction => "Step one instruction (F10)",
            super::machine_dock::StepUnit::Cycle => "Step one cycle (F10)",
        };
        if icon_button(ui, icons::STEP_OVER, step_tip, !paused).clicked() {
            self.step_selected_live_machine();
        }
    }

    fn config_selector(&mut self, ui: &mut egui::Ui) {
        let names: Vec<String> = self.configs().iter().map(|c| c.name.clone()).collect();
        if names.is_empty() {
            ui.label(theme::label("no run configs"));
            return;
        }
        let selected = self
            .selected_config()
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "select".to_owned());
        let mut chosen = None;
        egui::ComboBox::from_id_salt("run_config")
            .width((ui.available_width() - 8.0).clamp(50.0, 240.0))
            .truncate()
            .selected_text(theme::mono(
                &selected,
                metrics::STATUS_TEXT_SIZE,
                theme::TEXT,
            ))
            .show_ui(ui, |ui| {
                for (idx, name) in names.iter().enumerate() {
                    let active = idx == self.selected_config;
                    if ui
                        .selectable_label(
                            active,
                            theme::mono(name, metrics::STATUS_TEXT_SIZE, theme::TEXT),
                        )
                        .clicked()
                    {
                        chosen = Some(idx);
                    }
                }
            })
            .response
            .on_hover_text(selected);
        if let Some(idx) = chosen {
            self.request_config(idx);
        }
    }
}

fn menu_item(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.button(theme::mono(label, metrics::STATUS_TEXT_SIZE, theme::TEXT))
}

fn action_button(ui: &mut egui::Ui, text: &str, color: egui::Color32) -> egui::Response {
    ui.add(
        egui::Button::new(theme::mono(text, metrics::STATUS_TEXT_SIZE, color))
            .min_size(egui::vec2(74.0, TOP_BAR_CONTROL_HEIGHT)),
    )
}

fn icon_button(ui: &mut egui::Ui, glyph: &str, tip: &str, dim: bool) -> egui::Response {
    let size = egui::vec2(26.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered() && !dim;
    let color = if dim {
        theme::TEXT_FAINT
    } else if hovered {
        theme::TEXT
    } else {
        theme::TEXT_DIM
    };
    let painter = ui.painter_at(rect);
    if hovered {
        painter.rect_filled(rect, 0.0, theme::SURFACE);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::proportional(15.0),
        color,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, !dim, tip));
    if dim {
        resp.on_hover_text(format!("{tip} \u{00B7} pause to use"))
    } else {
        resp.on_hover_text(tip)
    }
}
