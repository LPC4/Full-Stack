use super::{FullStackApp, WorkspacePreset, metrics};
use crate::ui::theme;
use crate::ui::theme::icons;
use eframe::egui;
use full_stack::session::MachineState;

const TOP_BAR_CONTROL_HEIGHT: f32 = 28.0;
const GAP: f32 = 4.0;
const ICON_WIDTH: f32 = 28.0;
const GROUP_GAP: f32 = 12.0;
const ACTION_WIDTH: f32 = 3.0 * ICON_WIDTH + 2.0 * GAP;
const ACTIONS_WIDTH: f32 = 3.0 * ACTION_WIDTH + 2.0 * GAP;

impl FullStackApp {
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, now: f64, narrow: bool) {
        let separate_target = ui.available_width() < 480.0;
        ui.spacing_mut().item_spacing = egui::vec2(GAP, 0.0);
        // Only the target field and the primary action keep a fill at rest.
        let idle = &mut ui.visuals_mut().widgets.inactive;
        idle.weak_bg_fill = egui::Color32::TRANSPARENT;
        idle.bg_stroke = egui::Stroke::NONE;
        ui.horizontal(|ui| {
            ui.set_height(metrics::TOP_BAR_HEIGHT);
            ui.add_space(20.0 - metrics::PANEL_INSET_X);
            product_header(ui, separate_target);
            if separate_target {
                ui.add_space(8.0);
            } else {
                // Workspace controls start here; without the rule Files reads as a third tab.
                let (gap, _) = ui.allocate_exact_size(egui::vec2(21.0, 20.0), egui::Sense::hover());
                ui.painter().vline(
                    gap.center().x,
                    gap.y_range(),
                    egui::Stroke::new(1.0, theme::HAIRLINE),
                );
            }
            ui.spacing_mut().interact_size.y = TOP_BAR_CONTROL_HEIGHT;
            self.open_folder_menu(ui);
            if separate_target {
                self.target_controls(ui, false);
            } else if !narrow {
                self.session_bar(ui, now, false);
            }
        });
        if narrow {
            ui.horizontal(|ui| {
                ui.set_height(metrics::TOP_BAR_HEIGHT);
                self.session_bar(ui, now, separate_target);
            });
        }
    }

    fn session_bar(&mut self, ui: &mut egui::Ui, now: f64, separate_target: bool) {
        let compact = ui.available_width() < 550.0;
        ui.spacing_mut().interact_size.y = TOP_BAR_CONTROL_HEIGHT;
        if separate_target {
            ui.add_space((ui.available_width() - ACTIONS_WIDTH).max(0.0));
        } else {
            let width = ui.available_width() - ACTIONS_WIDTH - GROUP_GAP;
            ui.allocate_ui_with_layout(
                egui::vec2(width, TOP_BAR_CONTROL_HEIGHT),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| self.target_controls(ui, !compact),
            );
            ui.add_space(GROUP_GAP - GAP);
        }
        if self.machine_alive() {
            self.session_transport(ui, now, compact);
        } else {
            self.launch_controls(ui, now);
        }
    }

    fn target_controls(&mut self, ui: &mut egui::Ui, show_unit: bool) {
        let leading_space = (ui.available_width() - 300.0).max(0.0);
        let alive = self.machine_alive();
        if alive && show_unit {
            let unit = match self.step_unit {
                super::machine_dock::StepUnit::Line => "Line",
                super::machine_dock::StepUnit::Instruction => "Instruction",
                super::machine_dock::StepUnit::Cycle => "Cycle",
            };
            ui.add_enabled_ui(
                self.live
                    .as_ref()
                    .is_some_and(|live| live.state == MachineState::Paused),
                |ui| {
                    ui.menu_button(format!("{unit} {}", icons::CARET_DOWN), |ui| {
                        self.step_options(ui);
                    })
                    .response
                    .on_hover_text("Step unit and count")
                },
            )
            .response
            .on_disabled_hover_text("Pause to step");
        }
        if alive
            && self.config_has_screen()
            && ui.button("Screen").on_hover_text("Show screen").clicked()
        {
            self.screen_visible = Some(true);
        }
        self.config_selector(ui, ui.available_width() - leading_space);
    }

    fn open_folder_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(
            theme::ui(format!("Files {}", icons::CARET_DOWN), theme::TEXT),
            |ui| {
                if menu_item(ui, "Demo workspace")
                    .on_hover_text("Kernel, stdlib, user tools, and examples")
                    .clicked()
                {
                    self.open_workspace_preset(WorkspacePreset::Demo);
                }
                if menu_item(ui, "Lessons")
                    .on_hover_text("The lessons from the written guide, one folder each")
                    .clicked()
                {
                    self.open_workspace_preset(WorkspacePreset::Lessons);
                }
                #[cfg(not(target_arch = "wasm32"))]
                if menu_item(ui, "Browse...").clicked()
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
        if primary_button(ui, &format!("{} Run", icons::RUN))
            .on_hover_text("Run (Ctrl+R / F5)")
            .clicked()
        {
            self.run_selected_config(now);
        }
        if action_button(ui, &format!("{} Debug", icons::DEBUG))
            .on_hover_text("Run paused at entry (Shift+F5)")
            .clicked()
        {
            self.debug_selected_config(now);
        }
        if action_button(ui, &format!("{} Build", icons::BUILD))
            .on_hover_text("Build (Ctrl+B)")
            .clicked()
        {
            self.build_selected_config(now);
        }
    }

    fn session_transport(&mut self, ui: &mut egui::Ui, now: f64, compact: bool) {
        let paused = self
            .live
            .as_ref()
            .is_some_and(|live| live.state == MachineState::Paused);
        let (icon, verb, hint) = if paused {
            (icons::RUN, "Resume", "Resume (F5)")
        } else {
            (icons::PAUSE, "Pause", "Pause (F6)")
        };
        if primary_button(ui, &format!("{icon} {verb}"))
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
        ui.add_enabled_ui(paused, |ui| {
            if compact {
                let step = egui::Button::new(format!("Step {}", icons::CARET_DOWN))
                    .min_size(egui::vec2(ACTION_WIDTH, TOP_BAR_CONTROL_HEIGHT));
                egui::containers::menu::MenuButton::from_button(step).ui(ui, |ui| {
                    self.step_options(ui);
                    ui.separator();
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
        if icon_button(ui, icons::RESTART, "Restart (Ctrl+F5)", false).clicked() {
            self.restart_selected_config(now);
        }
        let mut stop = egui::text::LayoutJob::default();
        for (text, color) in [(icons::STOP, theme::DANGER), (" Stop", theme::TEXT)] {
            let font = egui::FontId::proportional(theme::UI_TEXT_SIZE);
            stop.append(text, 0.0, egui::TextFormat::simple(font, color));
        }
        if ui
            .add(egui::Button::new(stop).min_size(egui::vec2(
                ACTION_WIDTH - ICON_WIDTH - GAP,
                TOP_BAR_CONTROL_HEIGHT,
            )))
            .on_hover_text("Stop the session (Shift+F5)")
            .clicked()
        {
            self.stop_live_machine();
        }
    }

    fn step_buttons(&mut self, ui: &mut egui::Ui, paused: bool) {
        let step_tip = match self.step_unit {
            super::machine_dock::StepUnit::Line => "Step over source line (F10)",
            super::machine_dock::StepUnit::Instruction => "Step one instruction (F10)",
            super::machine_dock::StepUnit::Cycle => "Step one cycle (F10)",
        };
        if icon_button(ui, icons::STEP_OVER, step_tip, !paused).clicked() {
            self.step_selected_live_machine();
        }
        if icon_button(ui, icons::STEP_IN, "Step into (F11)", !paused).clicked() {
            self.step_into_selected_live_machine();
        }
        if icon_button(ui, icons::STEP_OUT, "Step out (Shift+F11)", !paused).clicked()
            && let Some(live) = &mut self.live
        {
            live.step_out();
        }
    }

    pub(super) fn config_selector(&mut self, ui: &mut egui::Ui, width: f32) {
        if self.configs().is_empty() {
            ui.label(theme::label("no run configs"));
            return;
        }
        let selected = self
            .selected_config()
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "select".to_owned());
        let mut chosen = None;
        ui.allocate_ui_with_layout(
            egui::vec2(width, TOP_BAR_CONTROL_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let field = &mut ui.visuals_mut().widgets.inactive;
                field.weak_bg_fill = theme::SURFACE;
                field.bg_stroke = egui::Stroke::new(1.0, theme::HAIRLINE_SOFT);
                egui::ComboBox::from_id_salt("run_config")
                    .icon(super::chrome::combo_caret)
                    .width(width)
                    .truncate()
                    .selected_text(theme::ui(&selected, theme::TEXT))
                    .show_ui(ui, |ui| {
                        for (idx, config) in self.configs().iter().enumerate() {
                            let active = idx == self.selected_config;
                            if ui
                                .selectable_label(active, theme::ui(&config.name, theme::TEXT))
                                .clicked()
                            {
                                chosen = Some(idx);
                            }
                        }
                    })
                    .response
                    .on_hover_text(selected);
            },
        );
        if let Some(idx) = chosen {
            self.request_config(idx);
        }
    }
}

const HEADER_TEXT_SIZE: f32 = 14.0;

// Sizes come from theme/header.css, so switching to the Guide moves only the highlight.
fn product_header(ui: &mut egui::Ui, compact: bool) {
    ui.spacing_mut().item_spacing.x = 0.0;
    if !compact {
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(72.0, TOP_BAR_CONTROL_HEIGHT),
            egui::Sense::hover(),
        );
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, "Full stack"));
        let galley = header_text(ui, "Full stack", theme::TEXT_STRONG, 600.0);
        let top = rect.center().y - galley.size().y / 2.0;
        ui.painter()
            .galley(egui::pos2(rect.left(), top), galley, theme::TEXT_STRONG);
        ui.add_space(12.0);
    }
    if surface_tab(ui, "Guide", 58.0, false)
        .on_hover_text("Switch to the Guide tab")
        .clicked()
    {
        open_guide(ui.ctx());
    }
    ui.add_space(4.0);
    surface_tab(ui, "IDE", 44.0, true);
    ui.spacing_mut().item_spacing.x = GAP;
}

fn header_text(
    ui: &egui::Ui,
    text: &str,
    color: egui::Color32,
    weight: f32,
) -> std::sync::Arc<egui::Galley> {
    let text = egui::RichText::new(text)
        .size(HEADER_TEXT_SIZE)
        .color(color)
        .variation(b"wght", weight);
    egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    )
}

fn surface_tab(ui: &mut egui::Ui, label: &str, width: f32, current: bool) -> egui::Response {
    let sense = if current {
        egui::Sense::hover()
    } else {
        egui::Sense::click()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, TOP_BAR_CONTROL_HEIGHT), sense);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, current, label)
    });
    if current {
        ui.painter()
            .rect_filled(rect, theme::RADIUS, theme::SURFACE);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            theme::RADIUS,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    let color = if current || resp.hovered() {
        theme::TEXT_STRONG
    } else {
        theme::TEXT_DIM
    };
    let galley = header_text(ui, label, color, if current { 500.0 } else { 400.0 });
    let corner = rect.center() - galley.size() / 2.0;
    ui.painter().galley(corner, galley, color);
    if current {
        resp
    } else {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
}

fn open_guide(ctx: &egui::Context) {
    #[cfg(target_arch = "wasm32")]
    {
        if !crate::web_reference::switch_to_guide() {
            ctx.open_url(egui::OpenUrl::new_tab("guide/"));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    ctx.open_url(egui::OpenUrl::new_tab(
        "https://lpc4.github.io/Full-Stack/guide/",
    ));
}

fn menu_item(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.button(theme::ui(label, theme::TEXT))
}

fn action_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(theme::ui(text, theme::TEXT))
            .min_size(egui::vec2(ACTION_WIDTH, TOP_BAR_CONTROL_HEIGHT)),
    )
}

// The one filled control on screen: it starts or continues the machine.
fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for (state, fill) in [
            (&mut widgets.inactive, theme::ACCENT_FILL),
            (&mut widgets.hovered, theme::ACCENT_FILL_HOVER),
            (&mut widgets.active, theme::ACCENT_FILL_HOVER),
        ] {
            state.weak_bg_fill = fill;
            state.bg_stroke = egui::Stroke::new(1.0, fill);
        }
        ui.add(
            egui::Button::new(theme::ui(text, egui::Color32::WHITE).variation(b"wght", 500.0))
                .min_size(egui::vec2(ACTION_WIDTH, TOP_BAR_CONTROL_HEIGHT)),
        )
    })
    .inner
}

fn icon_button(ui: &mut egui::Ui, glyph: &str, tip: &str, dim: bool) -> egui::Response {
    let size = egui::vec2(ICON_WIDTH, TOP_BAR_CONTROL_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered() && !dim;
    let color = if dim {
        theme::TEXT_FAINT
    } else if hovered {
        theme::TEXT_STRONG
    } else {
        theme::TEXT
    };
    let painter = ui.painter_at(rect);
    if hovered {
        painter.rect_filled(rect, theme::RADIUS, theme::SURFACE);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::proportional(16.0),
        color,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, !dim, tip));
    if dim {
        resp.on_hover_text(format!("{tip} \u{00B7} pause to use"))
    } else {
        resp.on_hover_text(tip)
    }
}
